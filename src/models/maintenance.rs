use laravel::db::Json;
use laravel::model::{create, model};
use laravel::time::Timestamp;

/// When and what the hub cleans up by itself, and when it looks for newer images. For the whole
/// hub, in one row.
#[model(table = "maintenance")]
pub struct Maintenance {
    #[serde(skip)]
    pub id: u64,
    #[default]
    pub cleanup_enabled: bool,
    /// Hours are in the hub's time zone.
    #[default]
    pub cleanup_hour: i64,
    /// Good versions of a service whose images stay on its machine.
    #[default]
    pub kept_versions: i64,
    /// Copies of repositories, folders of ended operations, old uploads and helper containers.
    #[default]
    pub cleanup_leftovers: bool,
    /// Untagged images that nothing uses.
    #[default]
    pub cleanup_untagged: bool,
    /// Only the untagged ones older than this.
    #[default]
    pub cleanup_untagged_days: i64,
    pub cleaned_at: Option<Timestamp>,
    pub cleanup_report: Option<Json<serde_json::Value>>,
    #[default]
    pub updates_hour: i64,
    pub updates_checked_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl Maintenance {
    /// The one row. The migration makes it, so the columns' defaults are the only ones there are;
    /// a hub that lost it gets it back.
    pub async fn current() -> laravel::Result<Self> {
        match Self::query().order_by(Self::id.asc()).first().await? {
            Some(maintenance) => Ok(maintenance),
            None => create!(Maintenance {}).await,
        }
    }
}
