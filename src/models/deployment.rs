use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::Service;

/// One deploy, stop or removal of a service, with its log.
#[model]
pub struct Deployment {
    pub id: u64,
    pub service_id: u64,
    #[default]
    pub action: String,
    #[default]
    pub status: String,
    pub log: Option<String>,
    /// The hub process running it.
    #[serde(skip)]
    pub runner: Option<String>,
    /// Refreshed while it runs. An unfinished row whose heartbeat stopped was cut off.
    #[serde(skip)]
    pub heartbeat_at: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub service: BelongsTo<Service>,
}

impl Deployment {
    pub fn is_active(&self) -> bool {
        matches!(self.status.as_str(), "waiting" | "queued" | "running")
    }
}
