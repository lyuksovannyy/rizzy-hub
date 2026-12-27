use std::path::PathBuf;

use hub_ops::Containers;
use hub_ops::git::Git;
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

    /// The image every server's T3 Code runs on.
    #[env("HUB_T3_IMAGE", default = "docker.io/library/node:22-bookworm")]
    pub t3_image: String,

    /// The `t3` npm package version, pinned.
    #[env("HUB_T3_VERSION", default = "0.1.16")]
    pub t3_version: String,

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

    /// The reverse proxies in front of the hub, as addresses or networks (`10.89.0.0/24`)
    /// separated by commas. Only these may say who the visitor is; empty trusts none.
    #[env("HUB_TRUSTED_PROXIES", default = "")]
    pub trusted_proxies: String,

    /// The program that runs containers on the hub's own machine. Tests put a stand-in here.
    #[env("HUB_PODMAN", default = "podman")]
    pub podman: String,

    /// The program that reads repositories by their address. Tests put a stand-in here.
    #[env("HUB_GIT", default = "git")]
    pub git: String,

    /// How many seconds a deployed container has to run before its deploy counts as good.
    #[env("HUB_DEPLOY_WATCH_SECONDS", default = 5)]
    pub deploy_watch_seconds: u32,

    /// How many seconds a proxy that is removed goes on serving its local names after the DNS
    /// servers lead elsewhere: they look for new names every 5 seconds, and an answer is kept for
    /// 60.
    #[env("HUB_NAME_MOVE_SECONDS", default = 65)]
    pub name_move_seconds: u32,
}

impl Hub {
    /// The container engine of the hub's own machine. Nothing else in the app may reach it, so
    /// that a test never does.
    pub fn containers(&self) -> Containers {
        Containers::local_through(&self.podman)
    }

    pub fn git(&self) -> Git {
        Git::through(&self.git)
    }

    pub fn data_dir(&self) -> PathBuf {
        PathBuf::from(&self.data_dir)
    }

    /// The proxies whose `X-Forwarded-*` headers count. `Err` names an entry that would let any
    /// visitor claim any address.
    pub fn trusted_proxies(&self) -> Result<Vec<&str>, &str> {
        let proxies = self.trusted_proxies.split([',', ' ']).filter(|proxy| !proxy.is_empty());

        proxies
            .map(|proxy| match proxy == "*" || proxy.ends_with("/0") {
                true => Err(proxy),
                false => Ok(proxy),
            })
            .collect()
    }

    pub fn timezone(&self) -> TimeZone {
        self.timezone
            .as_deref()
            .and_then(|name| TimeZone::get(name).ok())
            .or_else(|| TimeZone::try_system().ok())
            .unwrap_or(TimeZone::UTC)
    }
}
