use std::path::PathBuf;

use laravel::config::Section;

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
}

impl Hub {
    pub fn data_dir(&self) -> PathBuf {
        PathBuf::from(&self.data_dir)
    }
}
