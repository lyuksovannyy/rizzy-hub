use std::path::Path;

use hub_ops::{Containers, Engine, ManagedDatabase};
use laravel::crypt::Encrypted;
use laravel::model::{BelongsTo, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::config::hub::Hub;
use crate::models::{Project, Server};

/// A database in a project. Either the hub runs it (a managed database, `service_id` is
/// null), or it is a container of a service's Compose file the hub was told to look after.
/// Both can be dumped the same way, which is what backups use.
#[model(route_key = "uuid", hooks)]
pub struct Database {
    #[serde(skip)]
    pub id: u64,
    pub uuid: Uuid,
    pub project_id: u64,
    pub server_id: Option<u64>,
    pub service_id: Option<u64>,
    pub name: String,
    pub engine: String,
    pub version: Option<String>,
    pub container: String,
    /// Where a managed database listens on its server's WireGuard address.
    #[default]
    pub port: i64,
    pub database_name: Option<String>,
    pub username: Option<String>,
    #[serde(skip)]
    pub password: Option<Encrypted<String>>,
    #[serde(skip)]
    pub root_password: Option<Encrypted<String>>,
    #[default]
    pub status: String,
    pub log: Option<String>,
    /// The hub process working on it, and when it last said so. See `Deployment`.
    #[serde(skip)]
    pub runner: Option<String>,
    #[serde(skip)]
    pub heartbeat_at: Option<Timestamp>,
    /// For managed databases: `daily`, `weekly` or `off`. Adopted ones are backed up with their service.
    #[default]
    pub backup_schedule: String,
    #[default]
    pub backup_keep: i64,
    #[default]
    pub backup_hour: i64,
    /// When the schedule or the hour last changed.
    #[serde(skip)]
    pub backup_planned_at: Option<Timestamp>,
    /// When the operation ended that it runs since without a failure. For managed databases.
    #[serde(skip)]
    pub running_since: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub project: BelongsTo<Project>,
    #[belongs_to]
    pub server: BelongsTo<Option<Server>>,
}

/// Where a service reaches a database from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub host: String,
    pub port: u16,
}

impl Database {
    /// `None` for an engine this version of the hub doesn't know.
    pub fn kind(&self) -> Option<Engine> {
        Engine::from_key(&self.engine)
    }

    pub fn engine_label(&self) -> &str {
        self.kind().map_or(self.engine.as_str(), |engine| engine.label())
    }

    /// The file ending of its dumps; `None` when it has none and is copied with its volume.
    pub fn dump_extension(&self) -> Option<&'static str> {
        self.kind()?.dump_extension()
    }

    pub fn is_managed(&self) -> bool {
        self.service_id.is_none()
    }

    /// The network a project's databases and services share on each machine.
    pub fn network_for(project_id: u64) -> String {
        format!("rizzy-project-{project_id}")
    }

    pub fn container_for(name: &str) -> String {
        format!("{name}-db-{}", laravel::str::random(6).to_ascii_lowercase())
    }

    /// `DB_MAIN` for a database named `main`: the prefix of the variables services get.
    pub fn variable_prefix(&self) -> String {
        format!("DB_{}", self.name.to_ascii_uppercase().replace('-', "_"))
    }

    /// How a container on `from` (a server ID, or `None` for the hub's machine) reaches this
    /// database: by container name on the same machine, otherwise over WireGuard.
    pub fn endpoint_from(&self, from: Option<u64>, server: Option<&Server>) -> Option<Endpoint> {
        if from == self.server_id {
            self.local_endpoint()
        } else {
            self.wireguard_endpoint(server)
        }
    }

    pub fn local_endpoint(&self) -> Option<Endpoint> {
        Some(Endpoint {
            host: self.container.clone(),
            port: self.kind()?.port(),
        })
    }

    pub fn wireguard_endpoint(&self, server: Option<&Server>) -> Option<Endpoint> {
        Some(Endpoint {
            host: server?.wg_address.clone()?,
            port: u16::try_from(self.port).ok().filter(|p| *p > 0)?,
        })
    }

    /// `DB_MAIN_HOST`, `_PORT`, `_NAME`, `_USER`, `_PASSWORD` and `_URL` for an endpoint.
    pub fn variables(&self, endpoint: &Endpoint) -> Vec<(String, String)> {
        let Some(engine) = self.kind() else {
            return Vec::new();
        };
        let prefix = self.variable_prefix();
        let name = self.database_name.clone().unwrap_or_default();
        let user = self.username.clone().unwrap_or_default();
        let password = self.password.as_deref().cloned().unwrap_or_default();
        let query = if engine == Engine::MongoDb {
            "?authSource=admin"
        } else {
            ""
        };
        let url = format!(
            "{}://{user}:{password}@{}:{}/{name}{query}",
            engine.scheme(),
            endpoint.host,
            endpoint.port
        );

        [
            ("HOST", endpoint.host.clone()),
            ("PORT", endpoint.port.to_string()),
            ("NAME", name),
            ("USER", user),
            ("PASSWORD", password),
            ("URL", url),
        ]
        .into_iter()
        .map(|(key, value)| (format!("{prefix}_{key}"), value))
        .collect()
    }

    /// What the server needs to run a managed database. `None` for one found in a Compose file.
    pub fn managed(&self, server: Option<&Server>) -> Option<ManagedDatabase> {
        if !self.is_managed() {
            return None;
        }
        let engine = self.kind()?;

        let publish = server
            .and_then(Server::wireguard_ip)
            .zip(u16::try_from(self.port).ok().filter(|p| *p > 0));

        Some(ManagedDatabase {
            container: self.container.clone(),
            engine,
            version: self
                .version
                .clone()
                .unwrap_or_else(|| engine.default_version().to_owned()),
            network: Self::network_for(self.project_id),
            publish,
            database: self.database_name.clone().unwrap_or_default(),
            username: self.username.clone().unwrap_or_default(),
            password: self.password.as_deref().cloned().unwrap_or_default(),
            root_password: self.root_password.as_deref().cloned().unwrap_or_default(),
            runtime: server.map(Server::runtime_kind).unwrap_or_default(),
        })
    }

    pub async fn containers(&self, hub: &Hub) -> laravel::Result<Containers> {
        Server::containers_for(self.server_id, hub).await
    }

    /// Writes a consistent dump to `path` (on the hub's machine) and returns its size in
    /// bytes. This is the call backups make; the file name should end in
    /// `.{dump_extension()}`.
    pub async fn dump(&self, hub: &Hub, path: &Path) -> laravel::Result<u64> {
        let engine = self
            .kind()
            .ok_or_else(|| laravel::Error::msg(format!("the hub can't dump {}", self.engine)))?;
        let containers = self.containers(hub).await?;

        containers
            .dump(&self.container, engine, path)
            .await
            .map_err(|error| laravel::Error::msg(error.to_string()))
    }
}

crate::models::public_id!(Database);
