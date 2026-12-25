//! The logs of finished and running operations. Lists leave them out, because one can be 256 KB,
//! and ask for the one the reader opens.

use laravel::db::{self, AssertSqlSafe, Raw};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::models::{Backup, DatabaseBackup, Deployment, HubBackup};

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

/// The end of a failed or cancelled row's log, for `reason`. The byte length decides and characters are cut,
/// so it leaves room for four bytes each: MariaDB answers nothing when asked for more than there is.
pub fn failure(table: &'static str) -> Raw {
    db::raw!(AssertSqlSafe(format!(
        "case when {table}.status in ('failed', 'cancelled') then \
         case when length({table}.log) > 2000 then substr({table}.log, -500) else {table}.log end end"
    )))
}

/// Why an operation failed, in one line: what its log ends with.
pub fn reason(end_of_log: Option<&str>) -> Option<String> {
    const LONGEST: usize = 240;
    let end = end_of_log?.trim();
    let error = match end.rsplit_once("✗ ") {
        Some((_, error)) => error,
        None => end.lines().next_back()?,
    };
    let line = error.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        return None;
    }
    if line.chars().count() <= LONGEST {
        return Some(line);
    }

    Some(line.chars().take(LONGEST - 1).chain(['…']).collect())
}

#[cfg(test)]
mod tests {
    use super::reason;

    #[test]
    fn a_reason_is_the_error_a_log_ends_with() {
        assert_eq!(
            reason(Some("▸ Pull\n\n✗ podman failed:\n  no such image\n")).as_deref(),
            Some("podman failed: no such image")
        );
        assert_eq!(reason(Some("▸ Pull\ntimed out\n")).as_deref(), Some("timed out"));
        assert_eq!(reason(Some(" \n")), None);
        assert_eq!(reason(None), None);
        assert_eq!(reason(Some(&"ж".repeat(500))).unwrap().chars().count(), 240);
    }
}
