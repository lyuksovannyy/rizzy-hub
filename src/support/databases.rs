//! Running managed databases, and linking a project's databases into its services.
//!
//! Like deploys, the work runs in the background and its log lands on the database row.

use std::collections::BTreeMap;
use std::time::Duration;

use hub_ops::{Engine, Stack, Step};
use laravel::db::{self, Builder};
use laravel::model::update;
use laravel::task;
use serde::Serialize;

use crate::config::hub::Hub;
use crate::events::OperationKind;
use crate::models::{Database, DatabaseBackup, Server, Service};
use crate::support::backup_identity::Running;
use crate::support::operations::{self, BEAT, CUT_OFF};
use crate::support::registry::Reference;
use crate::support::{backups, database_backups, deploys, proxy_ports};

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

impl Action {
    /// The database's status while this runs.
    fn status(self) -> &'static str {
        match self {
            Action::Deploy => "deploying",
            Action::Remove { .. } => "removing",
            Action::Restore { .. } => "restoring",
        }
    }
}

/// An engine as the pages name it. The one list of them: no page keeps its own.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct EngineChoice {
    pub key: &'static str,
    pub label: &'static str,
    /// Its logo in the panel's set.
    pub brand: &'static str,
    /// Whether it can be added to a Compose file. The others are only recognised.
    pub offered: bool,
}

pub fn engines() -> Vec<EngineChoice> {
    Engine::ALL
        .into_iter()
        .map(|engine| EngineChoice {
            key: engine.key(),
            label: engine.label(),
            brand: engine.brand(),
            offered: Engine::OFFERED.contains(&engine),
        })
        .collect()
}

const BUSY: [&str; 4] = ["deploying", "updating", "removing", "restoring"];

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
        self.stack_from(service, &service.compose, service.variables())
    }

    /// The same with texts that aren't saved.
    pub fn stack_from(
        &self,
        service: &Service,
        compose: &str,
        env: BTreeMap<String, String>,
    ) -> hub_ops::Result<Stack> {
        let mut stack = Stack::parse(&service.app_name, compose, &self.with(env))?;
        stack.shared_networks = self.networks.clone();
        stack.warnings.extend(self.warnings.iter().cloned());

        Ok(stack)
    }

    /// Every variable a Compose file can read.
    pub fn with(&self, env: BTreeMap<String, String>) -> BTreeMap<String, String> {
        let mut variables = self.variables.clone();
        variables.extend(env);

        variables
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
    let mut taken: Vec<i64> = on_machine.get().await?.into_iter().map(|d| d.port).collect();
    taken.extend(proxy_ports::taken_by_proxy(server_id).await?.into_iter().map(i64::from));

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
/// the database. Goes by the `database` it was given, so one that showed a sign of life since
/// is left alone.
pub async fn recover(database: &mut Database) -> laravel::Result<()> {
    if !BUSY.contains(&database.status.as_str()) || is_busy(database) {
        return Ok(());
    }

    let as_seen = owned(database.id, database.runner.as_deref())
        .filter(Database::status.eq(database.status.as_str()))
        .filter(Database::heartbeat_at.eq(database.heartbeat_at));
    let log = database.log.take().unwrap_or_default();
    finish(as_seen, database, &database.status, Err(CUT_OFF.into()), log).await?;
    database.refresh().await
}

/// The database's row for as long as this runner's operation on it is unfinished. Everything an
/// operation writes goes through here.
fn owned(id: u64, runner: Option<&str>) -> Builder<Database> {
    Database::query()
        .filter(Database::id.eq(id))
        .filter(Database::runner.eq(runner.map(str::to_owned)))
        .filter(Database::status.is_in(BUSY))
}

/// The one way an operation on a database ends, whose row `unfinished` finds and whose status
/// was `status`. A removal that worked takes the row with it. Answers false when it had already
/// ended, because `recover` gave it up; nothing changes then, also not for an operation that was
/// started on the database since.
async fn finish(
    unfinished: Builder<Database>,
    database: &Database,
    status: &str,
    outcome: Result<(), String>,
    mut log: String,
) -> laravel::Result<bool> {
    if let Err(error) = &outcome {
        log.push_str(&format!("\n✗ {error}\n"));
    }

    let now = laravel::now().timestamp();
    let ended = if outcome.is_ok() && status == "removing" {
        unfinished.delete().await?
    } else {
        update!(unfinished {
            status: if outcome.is_ok() { "running" } else { "failed" },
            running_since: match outcome {
                Ok(()) => Some(database.running_since.unwrap_or(now)),
                Err(_) => database.running_since,
            },
            log: Some(log),
        })
        .await?
    };

    if ended == 0 {
        return Ok(false);
    }

    let kind = match status {
        "removing" => OperationKind::DatabaseRemove,
        "restoring" => OperationKind::DatabaseRestore,
        _ => OperationKind::DatabaseDeploy,
    };
    operations::announce(kind, Some(database.uuid), &database.name, &outcome.map(|()| Vec::new())).await;

    Ok(true)
}

/// Marks the database busy and starts the work without waiting for it. Answers false, and does
/// nothing, when another operation or a backup has the database.
pub async fn start(database: &mut Database, action: Action, hub: Hub) -> laravel::Result<bool> {
    recover(database).await?;
    database_backups::recover().await?;

    let id = database.id;
    let runner = operations::runner();
    let idle = Database::query()
        .filter(Database::id.eq(id))
        .filter(Database::status.is_not_in(BUSY))
        .filter(!db::exists(database_backups::under_way(id)));
    let running_since = match database.status.as_str() {
        "running" => Some(database.running_since.unwrap_or(database.created_at)),
        _ => None,
    };
    let claimed = update!(idle {
        status: action.status(),
        running_since,
        log: Some(String::new()),
        runner: Some(runner.clone()),
        heartbeat_at: laravel::now(),
    })
    .await?;
    if claimed == 0 {
        return Ok(false);
    }
    database.refresh().await?;

    let row = owned(id, Some(&runner));
    task::background(
        async move { operations::alive(Some(runner), BEAT, || beat(&row), run(id, &row, action, hub)).await },
    )?;

    Ok(true)
}

async fn beat(row: &Builder<Database>) -> laravel::Result<()> {
    update!(row.clone() {
        heartbeat_at: laravel::now()
    })
    .await?;

    Ok(())
}

/// Asked before every step that changes something, so an operation that was given up stops.
async fn keep(row: &Builder<Database>) -> Result<(), String> {
    operations::still_owned(row).await
}

async fn run(id: u64, row: &Builder<Database>, action: Action, hub: Hub) -> laravel::Result<()> {
    let mut database = Database::find_or_fail(id).await?;
    let mut log = String::new();
    let outcome = execute(&mut database, row, action, &hub, &mut log).await;
    if !finish(row.clone(), &database, action.status(), outcome, log).await? {
        tracing::warn!(
            database = id,
            "An operation ended after it had been given up as cut off"
        );
    }

    Ok(())
}

async fn execute(
    database: &mut Database,
    row: &Builder<Database>,
    action: Action,
    hub: &Hub,
    log: &mut String,
) -> Result<(), String> {
    // Databases made on the hub's machine before it joined WireGuard have no port yet.
    if let Some(engine) = database.kind()
        && action == Action::Deploy
        && database.port == 0
        && database.is_managed()
    {
        let port = free_port(engine, database.server_id).await.map_err(|e| e.to_string())?;
        update!(row.clone() { port }).await.map_err(|e| e.to_string())?;
        database.port = port;
    }

    let server = Server::machine(database.server_id).await.map_err(|e| e.to_string())?;
    let managed = database
        .managed(server.as_ref())
        .ok_or("only databases the hub started can be deployed or removed here")?;
    let containers = database.containers(hub).await.map_err(|e| e.to_string())?;

    if !matches!(action, Action::Remove { volume: false }) {
        // Files and terminals somebody has open on its data.
        keep(row).await?;
        containers
            .remove_helpers(&[managed.volume()])
            .await
            .map_err(|e| e.to_string())?;
    }

    let steps: Vec<Step> = match action {
        Action::Deploy => managed.deploy_steps().map_err(|e| e.to_string())?,
        Action::Remove { volume } => managed.remove_steps(volume),
        Action::Restore { backup_id } => return restore(database, row, &managed, backup_id, hub, log).await,
    };

    run_steps(&containers, row, steps, log).await
}

/// Downloads first, so a dead destination leaves the database as it was, then rebuilds it
/// empty and loads the dump.
async fn restore(
    database: &Database,
    row: &Builder<Database>,
    managed: &hub_ops::ManagedDatabase,
    backup_id: u64,
    hub: &Hub,
    log: &mut String,
) -> Result<(), String> {
    let engine = managed.engine;
    let (Some(extension), Some(load)) = (engine.dump_extension(), engine.load_script()) else {
        return Err(format!("{} has no dump to restore", engine.label()));
    };
    let backup = DatabaseBackup::find_or_fail(backup_id)
        .await
        .map_err(|e| e.to_string())?;
    // A name of its own: a restore that was given up may still clean up after itself...
    let workdir = hub
        .data_dir()
        .join("restores")
        .join(format!("database-{}-{}", backup.id, laravel::str::random(8)));
    tokio::fs::create_dir_all(&workdir).await.map_err(|e| e.to_string())?;
    let dump = workdir.join(format!("dump.{extension}"));

    let outcome = async {
        backups::fetch(&[(backup.key.clone(), dump.clone())], log).await?;

        let containers = database.containers(hub).await.map_err(|e| e.to_string())?;
        let mut steps = managed.remove_steps(true);
        steps.extend(managed.deploy_steps().map_err(|e| e.to_string())?);
        run_steps(&containers, row, steps, log).await?;

        log.push_str(&format!("▸ Wait for {} to initialise\n", engine.label()));
        containers
            .wait_ready(&managed.container, engine, START_TIMEOUT)
            .await
            .map_err(|e| e.to_string())?;

        keep(row).await?;
        log.push_str("▸ Load the dump\n");
        let complaints = containers
            .load(&managed.container, load, &dump)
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

async fn run_steps(
    containers: &hub_ops::Containers,
    row: &Builder<Database>,
    steps: Vec<Step>,
    log: &mut String,
) -> Result<(), String> {
    for step in steps {
        keep(row).await?;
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
/// except those the user stopped managing.
/// Returns the Compose names newly adopted that have a dump.
pub async fn adopt_detected(service: &Service) -> laravel::Result<Vec<String>> {
    let Ok(stack) = service.stack() else {
        return Ok(Vec::new());
    };
    let mut adopted = Vec::new();
    for compose in &stack.services {
        if service.unmanaged_databases.contains(&compose.name) {
            continue;
        }
        if let Some(database) = adopt(service, &stack, &compose.name).await?
            && database.dump_extension().is_some()
        {
            adopted.push(compose.name.clone());
        }
    }
    follow_running(service).await?;

    Ok(adopted)
}

/// Notes the engine and version each of the service's databases runs: that engine's tools dump it.
/// A saved file may name another under the same name, which counts once it is deployed. Only what
/// was never deployed goes by the saved file.
pub async fn follow_running(service: &Service) -> laravel::Result<()> {
    let databases = Database::query()
        .filter(Database::service_id.eq(service.id))
        .get()
        .await?;
    if databases.is_empty() {
        return Ok(());
    }
    let Ok(running) = Running::of(service).await? else {
        return Ok(());
    };
    let saved = service.stack().ok();

    for mut database in databases {
        let image = [Some(&running.stack), saved.as_ref()]
            .into_iter()
            .flatten()
            .find_map(|stack| {
                let is_its = |name: &str| stack.container_name(name) == database.container;
                stack.services.iter().find(|compose| is_its(&compose.name))
            })
            .map(|compose| compose.image.as_str());
        let Some((image, engine)) = image.and_then(|image| Some((image, Engine::detect(image)?))) else {
            continue;
        };
        let version = version_of(image);
        if database.engine != engine.key() || database.version != version {
            update!(database {
                engine: engine.key(),
                version,
            })
            .await?;
        }
    }

    Ok(())
}

/// The tag of an image, which for a database says its version.
fn version_of(image: &str) -> Option<String> {
    Reference::parse(image)?.tag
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
            version: version_of(&compose.image),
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
