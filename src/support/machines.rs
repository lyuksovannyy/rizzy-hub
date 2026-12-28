//! What runs on every machine, whoever started it: the machines themselves, and which service,
//! database or other stack a container, image or volume belongs to.

use std::collections::{BTreeMap, HashMap};
use std::net::Ipv4Addr;
use std::time::Duration;

use hub_ops::compose::STACK_LABEL;
use hub_ops::database::DATABASE_LABEL;
use hub_ops::{Containers, OpsError, inventory};
use laravel::task;
use serde::Serialize;

use crate::config::hub::Hub;
use crate::models::{Backup, Database, DatabaseBackup, Deployment, Server, Service};
use crate::support::displays::{self, Displays};
use crate::support::{backups, database_backups, databases, deploys};

/// A machine that doesn't answer in this time is shown as an error, not waited for.
const ANSWER_WITHIN: Duration = Duration::from_secs(25);

/// How Docker Compose and podman-compose mark what they start.
const COMPOSE_LABELS: [&str; 2] = ["com.docker.compose.project", "io.podman.compose.project"];

/// One machine as the pages name it: `local` for the hub's own, a server's UUID otherwise.
#[derive(Clone, Serialize)]
pub struct Machine {
    pub id: String,
    pub name: String,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub runtime: &'static str,
    #[serde(skip)]
    pub engine: Containers,
}

impl Machine {
    fn local(row: Option<Server>, hub: &Hub) -> Self {
        let engine = hub.containers();
        let (icon, color) = row
            .as_ref()
            .map(|server| (server.icon.clone(), server.color.clone()))
            .unwrap_or_default();

        Self {
            id: "local".into(),
            name: row.map_or_else(|| "This machine".to_owned(), |server| server.name),
            icon,
            color,
            runtime: engine.runtime().label(),
            engine,
        }
    }

    fn remote(server: &Server, hub: &Hub) -> Self {
        let engine = server.containers(hub);

        Self {
            id: server.uuid.to_string(),
            name: server.name.clone(),
            icon: server.icon.clone(),
            color: server.color.clone(),
            runtime: engine.runtime().label(),
            engine,
        }
    }

    /// The `{server}` route segment. The hub's own machine also answers to its server's UUID.
    pub async fn find(id: &str, hub: &Hub) -> laravel::Result<Self> {
        if id == "local" {
            return Ok(Self::local(Server::this_machine().await?, hub));
        }
        let server = Server::by_uuid(id).await?.ok_or_else(|| laravel::abort(404))?;

        Ok(if server.local {
            Self::local(Some(server), hub)
        } else {
            Self::remote(&server, hub)
        })
    }

    /// The hub's own machine first, then every server by name.
    pub async fn all(hub: &Hub) -> laravel::Result<Vec<Self>> {
        let mut machines = vec![Self::local(Server::this_machine().await?, hub)];
        machines.extend(
            Server::placeable()
                .await?
                .iter()
                .map(|server| Self::remote(server, hub)),
        );

        Ok(machines)
    }

    pub fn is_hub(&self) -> bool {
        self.id == "local"
    }

    /// Its address in the WireGuard network, where the proxies reach what runs on it.
    pub async fn wireguard_ip(&self) -> laravel::Result<Option<Ipv4Addr>> {
        let server = if self.is_hub() {
            Server::this_machine().await?
        } else {
            Server::by_uuid(&self.id).await?
        };

        Ok(server.and_then(|server| server.wireguard_ip()))
    }

    /// What the rows of its services and databases say in `server_id`: None for the hub's own.
    pub async fn server_id(&self) -> laravel::Result<Option<u64>> {
        Ok(match self.id.as_str() {
            "local" => None,
            uuid => Server::by_uuid(uuid).await?.map(|server| server.id),
        })
    }

    /// Whether a deploy, restore, stop or removal of a service or database is under way here. It
    /// may be about to use an image no container holds yet.
    pub async fn is_busy(&self) -> laravel::Result<bool> {
        deploys::recover().await?;
        let server_id = self.server_id().await?;
        let services: Vec<u64> = Deployment::query()
            .filter(Deployment::status.is_in(["queued", "running", "waiting"]))
            .get()
            .await?
            .into_iter()
            .map(|deployment| deployment.service_id)
            .collect();

        let in_services = Service::query()
            .filter(Service::id.is_in(services))
            .get()
            .await?
            .iter()
            .any(|service| service.server_id == server_id);

        Ok(in_services
            || Database::query()
                .filter(Database::service_id.is_null())
                .get()
                .await?
                .iter()
                .any(|database| database.server_id == server_id && databases::is_busy(database)))
    }
}

/// Waits for a machine's answer, but not for long. The error is what the page shows.
pub async fn answer<T>(work: impl Future<Output = hub_ops::Result<T>>) -> Result<T, String> {
    match task::timeout(ANSWER_WITHIN, work).await {
        Ok(Ok(found)) => Ok(found),
        Ok(Err(error)) => Err(said(&error)),
        Err(_) => Err(format!("No answer within {} seconds.", ANSWER_WITHIN.as_secs())),
    }
}

/// An error as a page shows it.
pub fn said(error: &OpsError) -> String {
    match error {
        OpsError::Failed { stderr, .. } if !stderr.is_empty() => cause(stderr),
        error => error.to_string(),
    }
}

/// What went wrong, without the warnings `ssh` prints before it.
pub fn cause(stderr: &str) -> String {
    let lines: Vec<&str> = stderr.lines().filter(|line| !line.starts_with("Warning: ")).collect();

    match lines[..] {
        [] => stderr.to_owned(),
        [line] => unresolved(line).unwrap_or_else(|| line.to_owned()),
        _ => lines.join("\n"),
    }
}

/// `ssh`'s most common complaint in words that say what to do.
fn unresolved(line: &str) -> Option<String> {
    let (host, _) = line
        .strip_prefix("ssh: Could not resolve hostname ")?
        .rsplit_once(": ")?;

    Some(format!(
        "Its address {host} does not resolve. Check the address on the server's page."
    ))
}

/// What a container, image or volume is part of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Owner {
    /// `service`, `database`, `removed`, `compose` or `hub`.
    pub kind: &'static str,
    /// Unique on its machine.
    pub key: String,
    pub name: String,
    pub href: Option<String>,
    /// What its owner chose, else the logo of the app or database it is.
    pub icon: Option<String>,
    pub color: Option<String>,
}

/// Every service and database the hub knows, by the name their containers carry.
pub struct Owners {
    services: HashMap<String, Owner>,
    databases: HashMap<String, Owner>,
}

impl Owners {
    pub async fn load(displays: &Displays) -> laravel::Result<Self> {
        let services = Service::query().get().await?.into_iter().map(|service| {
            let owner = Owner {
                icon: service.icon.or_else(|| displays.app_brand(&service.app_name)),
                color: service.color,
                kind: "service",
                key: service.app_name.clone(),
                name: service.name,
                href: Some(format!("/services/{}", service.uuid)),
            };
            (service.app_name, owner)
        });
        let databases = Database::query()
            .filter(Database::service_id.is_null())
            .get()
            .await?
            .into_iter()
            .map(|database| {
                let owner = Owner {
                    icon: database.kind().map(displays::brand),
                    color: None,
                    kind: "database",
                    key: database.container.clone(),
                    name: database.name,
                    href: Some(format!("/databases/{}", database.uuid)),
                };
                (database.container, owner)
            });

        Ok(Self {
            services: services.collect(),
            databases: databases.collect(),
        })
    }

    /// The service or database a container or volume is part of, told by the engine's name for it alone:
    /// `wiki-ab12cd-web`, `wiki-ab12cd_data`. `None` when the hub made nothing of that name.
    pub fn named(&self, name: &str) -> Option<Owner> {
        let of_stack = |app_name: &str| {
            name.strip_prefix(app_name)
                .is_some_and(|rest| rest.starts_with(['-', '_']))
        };
        let of_database = |container: &str| name == container || name.strip_suffix("-data") == Some(container);

        self.services
            .iter()
            .find(|(app_name, _)| of_stack(app_name))
            .or_else(|| self.databases.iter().find(|(container, _)| of_database(container)))
            .map(|(_, owner)| owner.clone())
    }

    /// Who `name` belongs to, by its labels. `None` for something started by hand.
    pub fn of(&self, name: &str, labels: &BTreeMap<String, String>) -> Option<Owner> {
        if inventory::hubs_part(name, labels).is_some() {
            return Some(Owner {
                kind: "hub",
                key: "rizzy-hub".into(),
                name: "Rizzy Hub".into(),
                href: None,
                icon: None,
                color: None,
            });
        }
        if let Some(stack) = labels.get(STACK_LABEL) {
            return Some(self.services.get(stack).cloned().unwrap_or_else(|| removed(stack)));
        }
        if let Some(database) = labels.get(DATABASE_LABEL) {
            return Some(
                self.databases
                    .get(database)
                    .cloned()
                    .unwrap_or_else(|| removed(database)),
            );
        }

        COMPOSE_LABELS
            .iter()
            .find_map(|label| labels.get(*label))
            .map(|project| Owner {
                kind: "compose",
                key: format!("compose/{project}"),
                name: project.clone(),
                href: None,
                icon: None,
                color: None,
            })
    }
}

/// The services and databases the hub is working on, by the name their containers carry, each with
/// what to tell whoever wants to act on such a container. The work needs the containers as it left
/// them: a database started during its backup would write to the volume being archived.
pub struct Busy {
    services: HashMap<String, &'static str>,
    databases: HashMap<String, &'static str>,
}

impl Busy {
    pub async fn load() -> laravel::Result<Self> {
        deploys::recover().await?;
        backups::recover().await?;
        database_backups::recover().await?;

        let deploying = Deployment::query()
            .filter(Deployment::status.is_in(["queued", "running", "waiting"]))
            .get()
            .await?
            .into_iter()
            .map(|deployment| deployment.service_id);
        let backing_up = Backup::query()
            .filter(Backup::status.is_in(["queued", "running"]))
            // One that is being uploaded has none of the containers.
            .filter(Backup::was_made_here())
            .get()
            .await?
            .into_iter()
            .map(|backup| backup.service_id);
        let ids: Vec<u64> = deploying.chain(backing_up).collect();
        let mut services = HashMap::new();
        for service in Service::query().filter(Service::id.is_in(ids)).get().await? {
            let reason = deploys::busy_message(&service).await?;
            services.insert(service.app_name, reason);
        }

        let dumped: Vec<u64> = DatabaseBackup::query()
            .filter(DatabaseBackup::status.is_in(["queued", "running"]))
            .get()
            .await?
            .into_iter()
            .map(|backup| backup.database_id)
            .collect();
        let databases = Database::query()
            .filter(Database::service_id.is_null())
            .get()
            .await?
            .into_iter()
            .filter_map(|database| {
                let reason = if dumped.contains(&database.id) {
                    "A backup of this database is running. Try again when it's done."
                } else if databases::is_busy(&database) {
                    "Wait for the running operation to finish."
                } else {
                    return None;
                };
                Some((database.container, reason))
            })
            .collect();

        Ok(Self { services, databases })
    }

    pub fn is_idle(&self) -> bool {
        self.services.is_empty() && self.databases.is_empty()
    }

    pub fn has(&self, service: &Service) -> bool {
        self.services.contains_key(&service.app_name)
    }

    /// Why a container with these labels has to be left alone for now.
    pub fn reason(&self, labels: &BTreeMap<String, String>) -> Option<&'static str> {
        labels
            .get(STACK_LABEL)
            .and_then(|stack| self.services.get(stack))
            .or_else(|| labels.get(DATABASE_LABEL).and_then(|name| self.databases.get(name)))
            .copied()
    }
}

/// The hub started it, for something that has since been removed.
fn removed(name: &str) -> Owner {
    Owner {
        kind: "removed",
        key: name.to_owned(),
        name: name.to_owned(),
        href: None,
        icon: None,
        color: None,
    }
}

#[cfg(test)]
mod tests {
    use super::cause;

    #[test]
    fn a_cause_leaves_out_the_warnings_before_it() {
        let unresolved = "Warning: Identity file key not accessible\nssh: Could not resolve hostname nas.example.test: Name or service not known";
        assert_eq!(
            cause(unresolved),
            "Its address nas.example.test does not resolve. Check the address on the server's page."
        );
        assert_eq!(
            cause("Warning: old\nssh: connect to host nas port 22: Connection refused"),
            "ssh: connect to host nas port 22: Connection refused"
        );
        assert_eq!(cause("Warning: only this"), "Warning: only this");
    }
}
