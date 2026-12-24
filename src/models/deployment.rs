use laravel::db::Condition;
use laravel::model::{BelongsTo, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::Service;

/// One deploy, stop or removal of a service, with its log.
#[model(route_key = "uuid", hooks)]
pub struct Deployment {
    #[serde(skip)]
    pub id: u64,
    pub uuid: Uuid,
    pub service_id: u64,
    #[default]
    pub action: String,
    /// Who asked for it: `manual`, `push` or `hub`. None on rows older than the column.
    pub trigger: Option<String>,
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

    /// `is_active` as a condition.
    pub fn is_unfinished() -> Condition {
        Deployment::status.is_in(["waiting", "queued", "running"])
    }
}

crate::models::public_id!(Deployment);
