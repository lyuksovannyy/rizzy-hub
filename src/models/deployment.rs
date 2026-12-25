use std::collections::BTreeMap;

use laravel::crypt::Encrypted;
use laravel::db::{Condition, Json};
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
    /// Who asked for it: `manual`, `push`, `hub` or `rollback`. None on rows older than the column.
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
    /// What it deployed, as it was then, for a rollback: the Compose file, the variables, the
    /// commit they came from and the machine (None is the hub's own). `compose` is None on
    /// anything but a deploy, and on deploys from before the hub kept it.
    #[serde(skip)]
    pub compose: Option<String>,
    #[serde(skip)]
    pub env: Option<Encrypted<String>>,
    pub commit: Option<String>,
    #[serde(skip)]
    pub server_id: Option<u64>,
    /// The ID of the image each Compose service ran on once all were up.
    #[serde(skip)]
    pub images: Option<Json<BTreeMap<String, String>>>,
    /// At least one of `images` is no longer on the machine.
    #[default]
    #[serde(skip)]
    pub images_gone: bool,
    /// Whether it got as far as the service's containers. None on rows older than the column.
    #[serde(skip)]
    pub changed: Option<bool>,
    /// The deployment a rollback returns to.
    #[serde(skip)]
    pub restores_id: Option<u64>,
    /// Someone wants it stopped; it does so before its next step.
    #[serde(skip)]
    pub cancel_requested_at: Option<Timestamp>,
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
