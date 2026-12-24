//! Running managed databases, and linking a project's databases into its services.
//!
//! Like deploys, the work runs in the background and its log lands on the database row.

use std::collections::BTreeMap;
use std::time::Duration;

use hub_ops::{Engine, Stack, Step};
use laravel::model::update;
use laravel::task;

use crate::config::hub::Hub;
use crate::events::OperationKind;
use crate::models::{Database, DatabaseBackup, Server, Service};
use crate::support::operations::{self, BEAT, CUT_OFF};
use crate::support::{backups, deploys};

/// How long a freshly started engine gets to initialise before a restore gives up on it.
const START_TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Deploy,
    /// Removes the container; the data volume too when `volume` is set. The row goes after.
    Remove {
        volume: bool,
    },
    /// Replaces everything in the database with a backup's dump: the data volume starts empty,
    /// the engine initialises it with the same credentials, then the dump is loaded.
    Restore {
        backup_id: u64,
    },
}

const BUSY: [&str; 3] = ["deploying", "removing", "restoring"];

/// What a service gets from its project's databases at deploy time.
#[derive(Debug, Default)]
pub struct Links {
    pub variables: BTreeMap<String, String>,
    pub networks: Vec<String>,
    pub warnings: Vec<String>,
}

impl Links {
    /// The service's stack with the database variables available to `${...}` (the service's
    /// own env wins) and its containers on the project network when a database shares it.
    pub fn stack(&self, service: &Service) -> hub_ops::Result<Stack> {
        let mut variables = self.variables.clone();
        variables.extend(service.variables());

        let mut stack = Stack::parse(&service.app_name, &service.compose, &variables)?;
        stack.shared_networks = self.networks.clone();
        stack.warnings.extend(self.warnings.iter().cloned());

        Ok(stack)
    }
}

pub async fn links(service: &Service) -> laravel::Result<Links> {
    let databases = Database::query()
        .filter(Database::project_id.eq(service.project_id))
        .filter(Database::service_id.is_null())
        .with(Database::server)
        .order_by(Database::name.asc())
        .get()
        .await?;

    let this_machine = Server::this_machine().await?;
    let mut links = Links::default();
    for database in &databases {
        let server = database
            .server
            .try_loaded()
            .and_then(Option::as_ref)
            .or(this_machine.as_ref());
        match database.endpoint_from(service.server_id, server) {
            Some(endpoint) => links.variables.extend(database.variables(&endpoint)),
            None => links.warnings.push(format!(
                "database {} is on another machine without a WireGuard address, so its {}_* variables are not set",
                database.name,
                database.variable_prefix()
            )),
        }
        if database.server_id == service.server_id && links.networks.is_empty() {
            links.networks.push(Database::network_for(service.project_id));
        }
    }

    Ok(links)
}

/// The first free port at or above the engine's own on a server, for the WireGuard listener.
pub async fn free_port(engine: Engine, server_id: Option<u64>) -> laravel::Result<i64> {
    let on_machine = match server_id {
        Some(id) => Database::query().filter(Database::server_id.eq(id)),
        None => Database::query().filter(Database::server_id.is_null()),
    };
    let taken: Vec<i64> = on_machine.get().await?.into_iter().map(|d| d.port).collect();

    let mut port = i64::from(engine.port());
    while taken.contains(&port) {
        port += 1;
    }
    Ok(port)
}

pub fn is_busy(database: &Database) -> bool {
    BUSY.contains(&database.status.as_str())
        && !operations::is_cut_off(database.runner.as_deref(), database.heartbeat_at, database.updated_at)
}

/// Fails an operation whose hub process stopped before it finished, so it no longer blocks
/// the database.
pub async fn recover(database: &mut Database) -> laravel::Result<()> {
    if !BUSY.contains(&database.status.as_str()) || is_busy(database) {
        return Ok(());
    }

    let log = database.log.take().unwrap_or_default();
    finish(database, Err(CUT_OFF.into()), log).await?;
    database.refresh().await
}

/// The one way an operation on a database ends. A removal that worked takes the row with it.
/// Answers false when it had already ended, because `recover` gave it up; nothing changes then,
/// also not for an operation that was started on the database since.
async fn finish(database: &Database, outcome: Result<(), String>, mut log: String) -> laravel::Result<bool> {
    if let Err(error) = &outcome {
        log.push_str(&format!("\n✗ {error}\n"));
    }

    let unfinished = Database::query()
        .filter(Database::id.eq(database.id))
        .filter(Database::runner.eq(database.runner.clone()))
        .filter(Database::status.is_in(BUSY));
    let ended = if outcome.is_ok() && database.status == "removing" {
        unfinished.delete().await?
    } else {
        update!(unfinished {
            status: if outcome.is_ok() { "running" } else { "failed" },
            log: Some(log),
        })
        .await?
    };

    if ended == 0 {
        return Ok(false);
    }

    let kind = match database.status.as_str() {
        "removing" => OperationKind::DatabaseRemove,
        "restoring" => OperationKind::DatabaseRestore,
        _ => OperationKind::DatabaseDeploy,
    };
    operations::announce(kind, Some(database.uuid), &database.name, &outcome.map(|()| Vec::new())).await;

    Ok(true)
}

/// Marks the database busy and starts the work without waiting for it.
pub async fn start(database: &mut Database, action: Action, hub: Hub) -> laravel::Result<()> {
    let status = match action {
        Action::Deploy => "deploying",
        Action::Remove { .. } => "removing",
        Action::Restore { .. } => "restoring",
    };
    let runner = operations::runner();
    update!(database {
        status,
        log: Some(String::new()),
        runner: Some(runner.clone()),
        heartbeat_at: laravel::now(),
    })
    .await?;

    let id = database.id;
    task::background(async move {
        operations::alive(Some(runner.clone()), BEAT, || beat(id, &runner), run(id, action, hub)).await
    })?;

    Ok(())
}

async fn beat(id: u64, runner: &str) -> laravel::Result<()> {
    let busy = Database::query()
        .filter(Database::id.eq(id))
        .filter(Database::runner.eq(runner))
        .filter(Database::status.is_in(BUSY));
    update!(busy {
        heartbeat_at: laravel::now()
    })
    .await?;

    Ok(())
}

async fn run(id: u64, action: Action, hub: Hub) -> laravel::Result<()> {
    let mut database = Database::find_or_fail(id).await?;
    let mut log = String::new();
    let outcome = execute(&mut database, action, &hub, &mut log).await;
    if !finish(&database, outcome, log).await? {
        tracing::warn!(
            database = id,
            "An operation ended after it had been given up as cut off"
        );
    }

    Ok(())
}

async fn execute(database: &mut Database, action: Action, hub: &Hub, log: &mut String) -> Result<(), String> {
    // Databases made on the hub's machine before it joined WireGuard have no port yet.
    if action == Action::Deploy && database.port == 0 && database.is_managed() {
        let port = free_port(database.kind(), database.server_id)
            .await
            .map_err(|e| e.to_string())?;
        update!(database { port }).await.map_err(|e| e.to_string())?;
    }

    let server = Server::machine(database.server_id).await.map_err(|e| e.to_string())?;
    let managed = database
        .managed(server.as_ref())
        .ok_or("only databases the hub started can be deployed or removed here")?;
    let containers = database.containers(hub).await.map_err(|e| e.to_string())?;

    let steps: Vec<Step> = match action {
        Action::Deploy => managed.deploy_steps().map_err(|e| e.to_string())?,
        Action::Remove { volume } => managed.remove_steps(volume),
        Action::Restore { backup_id } => return restore(database, &managed, backup_id, hub, log).await,
    };

    run_steps(&containers, steps, log).await
}

/// Downloads first, so a dead destination leaves the database as it was, then rebuilds it
/// empty and loads the dump.
async fn restore(
    database: &Database,
    managed: &hub_ops::ManagedDatabase,
    backup_id: u64,
    hub: &Hub,
    log: &mut String,
) -> Result<(), String> {
    let backup = DatabaseBackup::find_or_fail(backup_id)
        .await
        .map_err(|e| e.to_string())?;
    let workdir = hub.data_dir().join("restores").join(format!("database-{}", backup.id));
    tokio::fs::create_dir_all(&workdir).await.map_err(|e| e.to_string())?;
    let dump = workdir.join(format!("dump.{}", database.kind().dump_extension()));

    let outcome = async {
        backups::fetch(&[(backup.key.clone(), dump.clone())], log).await?;

        let containers = database.containers(hub).await.map_err(|e| e.to_string())?;
        let mut steps = managed.remove_steps(true);
        steps.extend(managed.deploy_steps().map_err(|e| e.to_string())?);
        run_steps(&containers, steps, log).await?;

        log.push_str(&format!("▸ Wait for {} to initialise\n", database.kind().label()));
        containers
            .wait_ready(&managed.container, database.kind(), START_TIMEOUT)
            .await
            .map_err(|e| e.to_string())?;

        log.push_str("▸ Load the dump\n");
        let complaints = containers
            .load(&managed.container, database.kind().load_script(), &dump)
            .await
            .map_err(|e| e.to_string())?;
        if !complaints.is_empty() {
            log.push_str("  The engine said (harmless when it only names what its start-up already made):\n");
            for line in deploys::tail(&complaints).lines() {
                log.push_str(&format!("    {line}\n"));
            }
        }
        Ok(())
    }
    .await;

    let _ = tokio::fs::remove_dir_all(&workdir).await;
    outcome
}

async fn run_steps(containers: &hub_ops::Containers, steps: Vec<Step>, log: &mut String) -> Result<(), String> {
    for step in steps {
        log.push_str(&format!("▸ {}\n", step.title));
        match containers.step(&step).await {
            Ok(_) => {}
            Err(error) if step.may_fail => log.push_str(&format!("  (skipped: {error})\n")),
            Err(error) => return Err(error.to_string()),
        }
    }

    Ok(())
}

/// Takes every database the service's Compose file runs under management (so backups dump it),
/// except those the user stopped managing. Returns the Compose names newly adopted.
pub async fn adopt_detected(service: &Service) -> laravel::Result<Vec<String>> {
    let Ok(stack) = service.stack() else {
        return Ok(Vec::new());
    };
    let mut adopted = Vec::new();
    for compose in &stack.services {
        if service.unmanaged_databases.contains(&compose.name) {
            continue;
        }
        if adopt(service, &stack, &compose.name).await?.is_some() {
            adopted.push(compose.name.clone());
        }
    }

    Ok(adopted)
}

/// Starts looking after one database the Compose file runs. `None` when it isn't a database
/// the hub knows, or already is managed. The file is never changed.
pub async fn adopt(service: &Service, stack: &Stack, compose_name: &str) -> laravel::Result<Option<Database>> {
    let Some(compose) = stack.services.iter().find(|s| s.name == compose_name) else {
        return Ok(None);
    };
    let Some(engine) = Engine::detect(&compose.image) else {
        return Ok(None);
    };
    let container = stack.container_name(compose_name);
    if Database::query()
        .filter(Database::container.eq(container.as_str()))
        .exists()
        .await?
    {
        return Ok(None);
    }

    let taken = Database::query()
        .filter(Database::project_id.eq(service.project_id))
        .filter(Database::name.eq(compose_name))
        .exists()
        .await?;
    let name = if taken {
        format!("{}-{compose_name}", service.app_name)
    } else {
        compose_name.to_owned()
    };

    Ok(Some(
        laravel::model::create!(Database {
            project_id: service.project_id,
            server_id: service.server_id,
            service_id: Some(service.id),
            name: &name,
            engine: engine.key(),
            version: compose.image.rsplit_once(':').map(|(_, tag)| tag.to_owned()),
            container: &container,
            database_name: None,
            username: None,
            password: None,
            root_password: None,
            log: None,
            runner: None,
        })
        .await?,
    ))
}
