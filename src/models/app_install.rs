use laravel::model::{BelongsTo, model};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::Service;

/// A service the hub installed from its catalog. Where it runs is the service's own `server_id`,
/// which a restore onto another machine changes. A copy written by hand has no row; the catalog
/// still finds it by its image.
#[model(route_key = "uuid", hooks)]
pub struct AppInstall {
    #[serde(skip)]
    pub id: u64,
    pub uuid: Uuid,
    pub app_key: String,
    pub role: InstallRole,
    #[serde(skip)]
    pub service_id: u64,
    /// The core an outpost belongs to.
    #[serde(skip)]
    pub parent_id: Option<u64>,
    /// Unique, so the database refuses a second install of whatever there may be only one of,
    /// even when both are asked for at the same moment. Null where any number may exist.
    #[serde(skip)]
    pub singleton_key: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub service: BelongsTo<Service>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum InstallRole {
    /// The one that holds the app's data and that its outposts report to.
    Core,
    Instance,
    /// A helper of a core, on another server.
    Outpost,
}

crate::models::public_id!(AppInstall);
