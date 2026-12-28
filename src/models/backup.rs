use laravel::db::{self, Condition, Json};
use laravel::model::{BelongsTo, HasMany, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::{Database, S3Destination, Service};
use crate::support::backup_identity::Identity;

/// One archive of every volume a service owns, kept under `prefix` on each destination.
#[model(route_key = "uuid", hooks)]
pub struct Backup {
    #[serde(skip)]
    pub id: u64,
    pub uuid: Uuid,
    pub service_id: u64,
    /// `schedule`, `manual` or `upload`.
    #[default]
    pub trigger: String,
    #[default]
    pub status: String,
    pub prefix: String,
    /// The archived Podman volumes, one per line.
    pub volumes: Option<String>,
    /// Database dumps taken alongside, as file names, one per line.
    pub dumps: Option<String>,
    /// What it belongs to, also stored as `manifest_key`. None on backups from before the hub
    /// kept it.
    #[serde(skip)]
    pub identity: Option<Json<Identity>>,
    /// What a good backup left out besides copies, one phrase per line.
    pub left: Option<String>,
    #[default]
    pub size_bytes: i64,
    pub log: Option<String>,
    /// The hub process running it, and when it last said so. See `Deployment`.
    #[serde(skip)]
    pub runner: Option<String>,
    #[serde(skip)]
    pub heartbeat_at: Option<Timestamp>,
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

    pub fn manifest_key(&self) -> String {
        format!("{}/manifest.json", self.prefix)
    }

    /// Every object a storage may have of it.
    pub fn keys(&self) -> Vec<String> {
        let volumes = self.volume_names().into_iter().map(|volume| self.key(volume));
        let dumps = self.dump_names().into_iter().map(|file| self.dump_key(file));

        volumes
            .chain(dumps)
            .chain(self.identity.is_some().then(|| self.manifest_key()))
            .collect()
    }

    pub fn is_active(&self) -> bool {
        matches!(self.status.as_str(), "queued" | "running")
    }

    /// Somebody brought it, from this hub or another.
    pub fn is_upload(&self) -> bool {
        self.trigger == "upload"
    }

    /// Worked, and at least one destination still has it: removing a destination takes its copies
    /// along.
    pub fn is_good() -> Condition {
        let held = BackupCopy::query()
            .filter(BackupCopy::backup_id.eq(Backup::id))
            .filter(BackupCopy::status.eq("succeeded"));

        Backup::status.eq("succeeded") & db::exists(held)
    }

    /// Not uploaded by a person: only these follow the schedule and the number to keep.
    pub fn was_made_here() -> Condition {
        Backup::trigger.ne("upload")
    }

    /// Good, but not on every destination it was meant for, or something else was left out.
    pub fn is_partial() -> Condition {
        let missing = BackupCopy::query()
            .filter(BackupCopy::backup_id.eq(Backup::id))
            .filter(BackupCopy::status.ne("succeeded"));

        Self::is_good() & (db::exists(missing) | Backup::left.is_not_null())
    }

    pub async fn latest_restorable(service_id: u64) -> laravel::Result<Option<Self>> {
        Backup::query()
            .filter(Backup::service_id.eq(service_id))
            .filter(Backup::is_good() & Backup::was_made_here())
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

/// A dump of a managed database, stored under `key` on every destination that took it.
#[model(route_key = "uuid", hooks)]
pub struct DatabaseBackup {
    #[serde(skip)]
    pub id: u64,
    pub uuid: Uuid,
    pub database_id: u64,
    #[default]
    pub trigger: String,
    #[default]
    pub status: String,
    pub key: String,
    #[default]
    pub size_bytes: i64,
    /// Names of the destinations holding it, one per line.
    pub stored_on: Option<String>,
    /// Why other destinations don't, one per line. A good backup with any is partial.
    pub missed: Option<String>,
    pub log: Option<String>,
    /// The hub process running it, and when it last said so. See `Deployment`.
    #[serde(skip)]
    pub runner: Option<String>,
    #[serde(skip)]
    pub heartbeat_at: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub database: BelongsTo<Database>,
}

impl DatabaseBackup {
    pub fn is_active(&self) -> bool {
        matches!(self.status.as_str(), "queued" | "running")
    }

    pub async fn latest_restorable(database_id: u64) -> laravel::Result<Option<Self>> {
        DatabaseBackup::query()
            .filter(DatabaseBackup::database_id.eq(database_id))
            .filter(DatabaseBackup::status.eq("succeeded"))
            .order_by(DatabaseBackup::id.desc())
            .first()
            .await
    }
}

/// The backups of a service that was removed together with them, until they are deleted
/// (`support::backup_removals`).
#[model]
pub struct BackupRemoval {
    pub id: u64,
    /// The service, which may be gone.
    pub service_id: u64,
    /// The operation that removes it. None when only the hub forgot it.
    pub deployment_id: Option<u64>,
    pub service_name: String,
    /// Where each storage has them.
    pub folder: String,
    pub objects: Json<Vec<Held>>,
    /// The hub process deleting them, and when it last said so. See `Deployment`.
    pub runner: Option<String>,
    pub heartbeat_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// What one destination has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Held {
    pub destination_id: u64,
    pub destination: String,
    pub keys: Vec<String>,
}

/// The public half of a recovery key. The newest one seals new hub backups.
#[model]
pub struct RecoveryKey {
    pub id: u64,
    pub recipient: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl RecoveryKey {
    pub async fn current() -> laravel::Result<Option<Self>> {
        RecoveryKey::query().order_by(RecoveryKey::id.desc()).first().await
    }
}

/// A sealed copy of the hub itself: its database, its keys and its APP_KEY.
#[model(route_key = "uuid", hooks)]
pub struct HubBackup {
    #[serde(skip)]
    pub id: u64,
    pub uuid: Uuid,
    pub recovery_key_id: u64,
    #[default]
    pub trigger: String,
    #[default]
    pub status: String,
    pub key: String,
    #[default]
    pub size_bytes: i64,
    pub stored_on: Option<String>,
    /// See `DatabaseBackup`.
    pub missed: Option<String>,
    pub log: Option<String>,
    /// The hub process running it, and when it last said so. See `Deployment`.
    #[serde(skip)]
    pub runner: Option<String>,
    #[serde(skip)]
    pub heartbeat_at: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub recovery_key: BelongsTo<RecoveryKey>,
}

crate::models::public_id!(Backup);

crate::models::public_id!(DatabaseBackup);

crate::models::public_id!(HubBackup);
