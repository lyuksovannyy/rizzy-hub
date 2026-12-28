//! The logs of finished and running operations. Lists leave them out, because one can be 256 KB,
//! and ask for the one the reader opens.

use laravel::db::{self, Condition};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::models::{Backup, DatabaseBackup, Deployment, HubBackup};
pub use crate::support::operations::{failure, reason};

#[derive(Serialize)]
pub struct OperationLog {
    status: String,
    log: String,
    finished_at: Option<Timestamp>,
}

macro_rules! log_of {
    ($operation:expr) => {
        Json(OperationLog {
            status: $operation.status,
            log: $operation.log.unwrap_or_default(),
            finished_at: $operation.finished_at,
        })
    };
}

pub async fn deployment(deployment: Deployment) -> Json<OperationLog> {
    log_of!(deployment)
}

pub async fn backup(backup: Backup) -> Json<OperationLog> {
    log_of!(backup)
}

pub async fn database_backup(backup: DatabaseBackup) -> Json<OperationLog> {
    log_of!(backup)
}

pub async fn hub_backup(backup: HubBackup) -> Json<OperationLog> {
    log_of!(backup)
}

/// Whether a row of `table` failed with `word` in its reason, for a list's search.
pub fn failed_with(table: &'static str, word: &str) -> Condition {
    db::expr(failure(table)).contains(word)
}
