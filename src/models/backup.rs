use laravel::model::{BelongsTo, HasMany, model};
use laravel::time::Timestamp;

use crate::models::{S3Destination, Service};

/// One archive of every volume a service owns, kept under `prefix` on each destination.
#[model]
pub struct Backup {
    pub id: u64,
    pub service_id: u64,
    /// `schedule` or `manual`.
    #[default]
    pub trigger: String,
    #[default]
    pub status: String,
    pub prefix: String,
    /// The archived Podman volumes, one per line.
    pub volumes: Option<String>,
    /// Database dumps taken alongside, as file names, one per line.
    pub dumps: Option<String>,
    #[default]
    pub size_bytes: i64,
    pub log: Option<String>,
    pub finished_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub service: BelongsTo<Service>,
    #[has_many]
    pub copies: HasMany<BackupCopy>,
}

impl Backup {
    pub fn volume_names(&self) -> Vec<&str> {
        self.volumes
            .as_deref()
            .unwrap_or_default()
            .lines()
            .filter(|line| !line.is_empty())
            .collect()
    }

    pub fn dump_names(&self) -> Vec<&str> {
        self.dumps
            .as_deref()
            .unwrap_or_default()
            .lines()
            .filter(|line| !line.is_empty())
            .collect()
    }

    pub fn key(&self, volume: &str) -> String {
        format!("{}/{volume}.tar.gz", self.prefix)
    }

    pub fn dump_key(&self, file: &str) -> String {
        format!("{}/dumps/{file}", self.prefix)
    }

    pub fn is_active(&self) -> bool {
        matches!(self.status.as_str(), "queued" | "running")
    }

    pub async fn latest_restorable(service_id: u64) -> laravel::Result<Option<Self>> {
        Backup::query()
            .filter(Backup::service_id.eq(service_id))
            .filter(Backup::status.eq("succeeded"))
            .order_by(Backup::id.desc())
            .first()
            .await
    }
}

/// A backup's copy on one destination. The first destination gets its copy before the others start.
#[model]
pub struct BackupCopy {
    pub id: u64,
    pub backup_id: u64,
    pub s3_destination_id: u64,
    #[default]
    pub status: String,
    pub detail: Option<String>,
    pub finished_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub backup: BelongsTo<Backup>,
    #[belongs_to]
    pub s3_destination: BelongsTo<S3Destination>,
}
