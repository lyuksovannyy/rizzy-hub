use std::net::Ipv4Addr;
use std::path::PathBuf;

use hub_ops::{Containers, Preflight, Runtime, SshTarget, Target};
use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::config::hub::Hub;

/// A remote machine the hub manages over SSH. Servers belong to the hub, not to one account.
///
/// `host` is the machine's real address and is used only to reach it over SSH and, for the
/// gateway, as the WireGuard endpoint. Everything else addresses the server by `wg_address`,
/// which stays the same when the machine behind it is replaced...
#[model(route_key = "uuid", hooks)]
pub struct Server {
    #[serde(skip)]
    pub id: u64,
    pub uuid: Uuid,
    pub name: String,
    pub host: String,
    #[default]
    pub port: i64,
    pub username: String,
    pub public_key: String,
    #[default]
    pub status: String,
    /// Why the last check could not reach it.
    pub status_detail: Option<String>,
    #[serde(skip)]
    pub preflight: Option<String>,
    pub checked_at: Option<Timestamp>,
    pub wg_address: Option<String>,
    pub wg_public_key: Option<String>,
    #[default]
    pub wg_gateway: bool,
    pub wg_endpoint: Option<String>,
    /// The machine the hub itself runs on. Services and databases with no server live here;
    /// this row gives that machine its SSH access and WireGuard address.
    #[default]
    pub local: bool,
    /// `podman` or `docker`: the container engine the hub drives here. The hub's own machine
    /// is always Podman.
    #[default]
    pub runtime: String,
    /// When the health watch last looked, every few minutes, and why it could not get in; the
    /// figures are from the last time it could.
    pub sampled_at: Option<Timestamp>,
    pub sample_error: Option<String>,
    pub cpu_percent: Option<i64>,
    pub memory_used_bytes: Option<i64>,
    pub memory_total_bytes: Option<i64>,
    pub disk_used_bytes: Option<i64>,
    pub disk_total_bytes: Option<i64>,
    /// Drawn before the name: a hub icon, `brand:…` or a link (`support::icons`).
    pub icon: Option<String>,
    /// One of `support::looks::COLORS`.
    pub color: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl Server {
    /// The row for the hub's own machine, once it has been added.
    pub async fn this_machine() -> laravel::Result<Option<Self>> {
        Self::query().filter(Self::local.eq(true)).first().await
    }

    /// The machine behind a `server_id`: that server, or the hub's own machine for `None`.
    pub async fn machine(server_id: Option<u64>) -> laravel::Result<Option<Self>> {
        match server_id {
            Some(id) => Ok(Some(Self::find_or_fail(id).await?)),
            None => Self::this_machine().await,
        }
    }

    /// Servers a service or database can be placed on. The hub's own machine is offered as
    /// "local" instead, so one machine never has two names.
    pub async fn placeable() -> laravel::Result<Vec<Self>> {
        Self::query()
            .filter(Self::local.eq(false))
            .order_by(Self::name.asc())
            .get()
            .await
    }

    /// The `server_id` to store when this server is picked: the hub's own machine counts as local.
    pub fn placement(&self) -> Option<u64> {
        (!self.local).then_some(self.id)
    }

    pub fn key_path(hub: &Hub, id: u64) -> PathBuf {
        hub.data_dir().join("ssh").join(format!("server-{id}"))
    }

    pub fn wireguard_key_path(hub: &Hub, id: u64) -> PathBuf {
        hub.data_dir().join("wireguard").join(format!("server-{id}.key"))
    }

    pub fn known_hosts(hub: &Hub) -> PathBuf {
        hub.data_dir().join("ssh").join("known_hosts")
    }

    pub fn ssh(&self, hub: &Hub) -> SshTarget {
        SshTarget {
            host: self.host.clone(),
            port: self.ssh_port(),
            user: self.username.clone(),
            key_path: Self::key_path(hub, self.id),
            known_hosts: Self::known_hosts(hub),
        }
    }

    pub fn runtime_kind(&self) -> Runtime {
        Runtime::parse(&self.runtime).unwrap_or_default()
    }

    /// What to tell the person when `feature` is asked of a server that runs Docker. The hub's
    /// own parts run on Podman only; Docker servers host the person's projects.
    pub fn podman_only(&self, feature: &str) -> Option<String> {
        (self.runtime_kind() == Runtime::Docker).then(|| {
            format!(
                "{feature} runs on Podman only, and {} runs Docker. Pick a server that runs Podman.",
                self.name
            )
        })
    }

    /// The server's container engine, reached over SSH.
    pub fn containers(&self, hub: &Hub) -> Containers {
        Containers::new(Target::Remote(self.ssh(hub)), self.runtime_kind())
    }

    /// The engine behind a `server_id`: that server's, or the local Podman for `None`.
    pub async fn containers_for(server_id: Option<u64>, hub: &Hub) -> laravel::Result<Containers> {
        Ok(match server_id {
            None => hub.containers(),
            Some(id) => Self::find_or_fail(id).await?.containers(hub),
        })
    }

    pub fn ssh_port(&self) -> u16 {
        u16::try_from(self.port).unwrap_or(22)
    }

    pub fn wireguard_ip(&self) -> Option<Ipv4Addr> {
        self.wg_address.as_deref().and_then(|address| address.parse().ok())
    }

    /// Where the other servers dial this one when it is the gateway: its public endpoint if
    /// set (a home router's DDNS name, say), otherwise its SSH host.
    pub fn gateway_endpoint(&self) -> hub_ops::Result<String> {
        hub_ops::wireguard::endpoint(self.wg_endpoint.as_deref().unwrap_or(&self.host))
    }

    pub fn preflight_report(&self) -> Option<Preflight> {
        self.preflight
            .as_deref()
            .and_then(|json| serde_json::from_str(json).ok())
    }
}

crate::models::public_id!(Server);
