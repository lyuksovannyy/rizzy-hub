//! The logs of finished and running operations. Lists leave them out, because one can be 256 KB,
//! and ask for the one the reader opens.

use laravel::db::{self, AssertSqlSafe, Condition, Raw};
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

/// Whether a row of `table` failed with `word` in its reason, for a list's search.
pub fn failed_with(table: &'static str, word: &str) -> Condition {
    db::expr(failure(table)).contains(word)
}

/// Why an operation failed, in one line: what its log ends with. One that is too long loses its
/// middle, because it starts with what was tried and ends with the cause.
pub fn reason(end_of_log: Option<&str>) -> Option<String> {
    const LONGEST: usize = 240;
    const START: usize = 80;
    let end = end_of_log?.trim();
    let error = match end.rsplit_once("✗ ") {
        Some((_, error)) => error,
        None => end.lines().next_back()?,
    };
    let line = error.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        return None;
    }
    let length = line.chars().count();
    if length <= LONGEST {
        return Some(line);
    }

    let end = line.chars().skip(length - (LONGEST - START - 1));
    Some(line.chars().take(START).chain(['…']).chain(end).collect())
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
        let long = format!("Error: copying {}: toomanyrequests", "layer ".repeat(80));
        let cut = reason(Some(&long)).unwrap();
        assert!(cut.starts_with("Error: copying") && cut.ends_with(": toomanyrequests"));
    }
}
