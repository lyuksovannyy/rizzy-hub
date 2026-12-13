use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::{Server, Service};

/// T3 Code on one server. It runs as an ordinary service, so deploys, logs, domains and
/// backups treat it like any other. The main instance is linked to every other one.
#[model]
pub struct AgentInstance {
    #[serde(skip)]
    pub id: u64,
    #[serde(skip)]
    pub server_id: u64,
    #[serde(skip)]
    pub service_id: u64,
    #[default]
    pub main: bool,
    /// What the last pairing run said about this instance.
    pub pairing: Option<String>,
    pub paired_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub server: BelongsTo<Server>,
    #[belongs_to]
    pub service: BelongsTo<Service>,
}

impl AgentInstance {
    pub async fn main_one() -> laravel::Result<Option<Self>> {
        Self::query().filter(Self::main.eq(true)).first().await
    }

    pub async fn for_server(server: &Server) -> laravel::Result<Option<Self>> {
        Self::query().filter(Self::server_id.eq(server.id)).first().await
    }
}
