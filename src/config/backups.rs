//! What backups of services start as. Written here and nowhere else: a project copies `DEFAULTS`
//! when it is made and is on its own from then on, and a service follows its project or has
//! settings of its own (`support::backup_plans`).

/// The first of the three levels.
pub struct BackupDefaults {
    /// Whether new services are backed up without being asked for it.
    pub enabled: bool,
    /// `daily` or `weekly`.
    pub schedule: &'static str,
    /// In the hub's time zone.
    pub hour: i64,
    /// How many good backups stay; older ones are deleted from every destination.
    pub keep: i64,
}

pub const DEFAULTS: BackupDefaults = BackupDefaults {
    enabled: false,
    schedule: "daily",
    hour: 3,
    keep: 3,
};

/// How long after its hour the hub's nightly work may still start. A hub that was down all night
/// skips that night rather than stopping services in the middle of the day.
pub const WINDOW_HOURS: i64 = 4;
