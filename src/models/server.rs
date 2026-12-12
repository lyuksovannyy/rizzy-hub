use std::path::PathBuf;

use hub_ops::{Preflight, SshTarget};
use laravel::model::model;
use laravel::time::Timestamp;

use crate::config::hub::Hub;

/// A remote machine the hub manages over SSH. Servers belong to the hub, not to one account.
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
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl Server {
    pub fn key_path(hub: &Hub, id: u64) -> PathBuf {
        hub.data_dir().join("ssh").join(format!("server-{id}"))
    }

    pub fn ssh(&self, hub: &Hub) -> SshTarget {
        SshTarget {
            host: self.host.clone(),
            port: u16::try_from(self.port).unwrap_or(22),
            user: self.username.clone(),
            key_path: Self::key_path(hub, self.id),
            known_hosts: hub.data_dir().join("ssh").join("known_hosts"),
        }
    }

    pub fn preflight_report(&self) -> Option<Preflight> {
        self.preflight
            .as_deref()
            .and_then(|json| serde_json::from_str(json).ok())
    }
}
