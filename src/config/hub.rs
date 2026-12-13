use std::path::PathBuf;

use laravel::config::Section;
use laravel::time::tz::TimeZone;

/// Rizzy Hub's own settings, read from `HUB_*` variables in `.env`.
#[derive(Debug, Clone, Section)]
pub struct Hub {
    /// Minutes without a request before full access locks again.
    #[env("HUB_UNLOCK_IDLE_MINUTES", default = 60)]
    pub unlock_idle_minutes: i64,

    /// Hours after which full access locks even while in use.
    #[env("HUB_UNLOCK_MAX_HOURS", default = 12)]
    pub unlock_max_hours: i64,

    /// Where SSH keys and known_hosts for remote servers live.
    #[env("HUB_DATA_DIR", default = "storage/app/private")]
    pub data_dir: String,

    /// The image each account's T3 Code container runs on.
    #[env("HUB_T3_IMAGE", default = "docker.io/library/node:22-bookworm")]
    pub t3_image: String,

    /// The `t3` npm package version, pinned.
    #[env("HUB_T3_VERSION", default = "0.1.16")]
    pub t3_version: String,

    /// Account N's T3 Code listens on this port plus N.
    #[env("HUB_T3_PORT_BASE", default = 3780)]
    pub t3_port_base: u16,

    /// The host interface T3 Code ports are published on.
    #[env("HUB_T3_BIND", default = "127.0.0.1")]
    pub t3_bind: String,

    /// The host name browsers use to reach T3 Code; defaults to APP_URL's host.
    #[env("HUB_T3_PUBLIC_HOST")]
    pub t3_public_host: Option<String>,

    /// The timezone backup hours are in, such as `Europe/Berlin`; defaults to the machine's.
    #[env("HUB_TIMEZONE")]
    pub timezone: Option<String>,

    /// The Podman container running the hub's own MariaDB, which the hub backup dumps.
    #[env("HUB_DB_CONTAINER", default = "rizzy-mariadb")]
    pub db_container: String,

    /// The hour (0-23, in `HUB_TIMEZONE`) the hub backs itself up every night.
    #[env("HUB_BACKUP_HOUR", default = 2)]
    pub backup_hour: i64,

    /// How many of the hub's own backups to keep.
    #[env("HUB_BACKUP_KEEP", default = 14)]
    pub backup_keep: i64,

    /// The ACME directory wildcard certificates come from. Empty turns wildcards off, so every
    /// public name gets a per-name certificate from its proxy instead.
    #[env("HUB_ACME_DIRECTORY", default = "https://acme-v02.api.letsencrypt.org/directory")]
    pub acme_directory: String,
}

impl Hub {
    pub fn data_dir(&self) -> PathBuf {
        PathBuf::from(&self.data_dir)
    }

    pub fn timezone(&self) -> TimeZone {
        self.timezone
            .as_deref()
            .and_then(|name| TimeZone::get(name).ok())
            .or_else(|| TimeZone::try_system().ok())
            .unwrap_or(TimeZone::UTC)
    }
}
