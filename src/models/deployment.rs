use std::collections::BTreeMap;

use laravel::crypt::Encrypted;
use laravel::db::{Condition, Json};
use laravel::model::{BelongsTo, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::Service;
use crate::support::backup_identity::Repository;

/// One deploy, stop or removal of a service, with its log.
#[model(route_key = "uuid", hooks)]
pub struct Deployment {
    #[serde(skip)]
    pub id: u64,
    pub uuid: Uuid,
    pub service_id: u64,
    #[default]
    pub action: String,
    /// Who asked for it, by `support::deploys::Trigger`. None on rows older than the column.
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
    /// On a deploy without `compose`: the file and the variables its service had when the hub began to
    /// ask. Good enough to tell its ports, not to roll back to.
    #[serde(skip)]
    pub presumed_compose: Option<String>,
    #[serde(skip)]
    pub presumed_env: Option<Encrypted<String>>,
    pub commit: Option<String>,
    /// The repository `compose` came from. None for a file written by hand, and on a deploy with a
    /// `commit` from before the hub noted it.
    #[serde(skip)]
    pub git_source: Option<Json<Repository>>,
    #[serde(skip)]
    pub server_id: Option<u64>,
    /// The ID of the image each Compose service ran on once all were up.
    #[serde(skip)]
    pub images: Option<Json<BTreeMap<String, String>>>,
    /// At least one of `images` is no longer on the machine.
    #[default]
    #[serde(skip)]
    pub images_gone: bool,
    /// Which of them the hub saw leave. None with `images_gone` on rows older than the column, where
    /// the cleanup finds out again.
    #[serde(skip)]
    pub gone_images: Option<Json<Vec<String>>>,
    /// The IDs of the images it pulled or built that are still on the machine, until its containers
    /// are in service: from then on they are among `images`.
    #[serde(skip)]
    pub fetched_images: Option<Json<Vec<String>>>,
    /// Whether it got as far as the service's containers. None on rows older than the column.
    #[serde(skip)]
    pub changed: Option<bool>,
    /// The deployment a rollback returns to.
    #[serde(skip)]
    pub restores_id: Option<u64>,
    /// What it left running, as JSON by Compose service: each container's ID and the settings it
    /// was made from, secrets among them.
    #[serde(skip)]
    pub containers: Option<Encrypted<String>>,
    /// What another process needs to finish or undo it, as JSON. Set from the first new
    /// container until the end.
    #[serde(skip)]
    pub held: Option<Encrypted<String>>,
    /// What an automatic update changes, by Compose service.
    pub updated_images: Option<Json<BTreeMap<String, ImageChange>>>,
    /// Someone wants it stopped; it does so before its next step.
    #[serde(skip)]
    pub cancel_requested_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub service: BelongsTo<Service>,
}

/// One image an automatic update replaces: the digest that ran and the one that comes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageChange {
    pub image: String,
    pub from: Option<String>,
    pub to: String,
    /// The newer version, when the tag changes too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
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
