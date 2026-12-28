use laravel::event::Event;
use laravel::str::Uuid;

/// A long operation ended, whichever way. Dispatched once for each, after its row has its last
/// status and log, also when the operation was found cut off by a restart.
#[derive(Debug, Clone, Event)]
pub struct OperationFinished {
    pub kind: OperationKind,
    /// The service's or database's `uuid`; none for a backup of the hub itself. The row may be
    /// gone: a removal ends with it.
    pub subject: Option<Uuid>,
    pub outcome: Outcome,
    /// One line that names the subject and, when something went wrong, says what.
    pub summary: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OperationKind {
    Deploy,
    Stop,
    Remove,
    /// A service's volumes, from a backup. The deploy that follows is an operation of its own.
    Restore,
    /// A deploy of what an earlier one ran.
    Rollback,
    Backup,
    /// A backup somebody brought, on its way to the storage.
    BackupUpload,
    DatabaseDeploy,
    DatabaseRemove,
    DatabaseRestore,
    DatabaseBackup,
    HubBackup,
}

impl OperationKind {
    /// What it is called in a sentence.
    pub fn label(self) -> &'static str {
        match self {
            Self::Deploy | Self::DatabaseDeploy => "deploy",
            Self::Stop => "stop",
            Self::Remove | Self::DatabaseRemove => "removal",
            Self::Restore | Self::DatabaseRestore => "restore",
            Self::Rollback => "rollback",
            Self::BackupUpload => "backup upload",
            Self::Backup | Self::DatabaseBackup | Self::HubBackup => "backup",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Outcome {
    Succeeded,
    /// It worked, but left something to look at: a destination without its copy, or a container
    /// that did not start again.
    Partial,
    Failed,
    /// Someone stopped it on purpose.
    Cancelled,
}
