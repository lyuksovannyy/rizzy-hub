use std::net::Ipv4Addr;
use std::path::PathBuf;

use hub_ops::{Preflight, SshTarget};
use laravel::model::model;
use laravel::time::Timestamp;

use crate::config::hub::Hub;

/// A remote machine the hub manages over SSH. Servers belong to the hub, not to one account.
///
/// `host` is the machine's real address and is used only to reach it over SSH and, for the
/// gateway, as the WireGuard endpoint. Everything else addresses the server by `wg_address`,
/// which stays the same when the machine behind it is replaced...
#[model]
pub struct Server {
    pub id: u64,
    pub name: String,
    pub host: String,
    #[default]
    pub port: i64,
    pub username: String,
    pub public_key: String,
    #[default]
    pub status: String,
    #[serde(skip)]
    pub preflight: Option<String>,
    pub checked_at: Option<Timestamp>,
    pub wg_address: Option<String>,
    pub wg_public_key: Option<String>,
    #[default]
    pub wg_gateway: bool,
    pub wg_endpoint: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl Server {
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
