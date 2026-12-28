//! How the last thing the hub did to a service ended, in the sentence its page says once it is over.

use laravel::db::{self, col};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::models::{BackupCopy, Service};
use crate::support::operations::{failure, reason};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Outcome {
    /// Of the deployment or backup, so a page tells a new one from the one it knows.
    pub uuid: Uuid,
    pub ok: bool,
    pub text: String,
}

#[derive(db::FromRow)]
struct Ended {
    uuid: Uuid,
    action: String,
    trigger: Option<String>,
    status: String,
    restores_id: Option<u64>,
    finished_at: Option<Timestamp>,
}

#[derive(db::FromRow)]
struct Copied {
    id: u64,
    uuid: Uuid,
    status: String,
    left: Option<String>,
    failure: Option<String>,
    finished_at: Option<Timestamp>,
}

/// Only for a service nothing is being done to.
pub async fn last(service: &Service) -> laravel::Result<Option<Outcome>> {
    let operation: Option<Ended> = db::table("deployments")
        .select(["uuid", "action", "trigger", "status", "restores_id", "finished_at"])
        .filter(col("service_id").eq(service.id))
        .order_by(col("id").desc())
        .first()
        .await?;
    let backup: Option<Copied> = db::table("backups")
        .select(["id", "uuid", "status", "left", "finished_at"])
        .add_select([failure("backups").alias("failure")])
        .filter(col("service_id").eq(service.id))
        .filter(col("trigger").ne("upload"))
        .order_by(col("id").desc())
        .first()
        .await?;

    let is_backup_newer = backup.as_ref().is_some_and(|backup| {
        operation
            .as_ref()
            .is_none_or(|operation| backup.finished_at > operation.finished_at)
    });
    if is_backup_newer && let Some(backup) = backup {
        return of_backup(backup).await.map(Some);
    }

    Ok(operation.map(of_operation))
}

fn of_operation(operation: Ended) -> Outcome {
    let trigger = operation.trigger.as_deref().unwrap_or_default();
    let (done, what) = match operation.action.as_str() {
        "stop" => ("Stopped.", "Stopping it"),
        "restore" => ("Restored.", "The restore"),
        "remove" => ("Removed.", "Removing it"),
        _ if trigger == "restore" => (
            "Restored. It runs with the data of the backup.",
            "The backup is restored, but its deployment",
        ),
        _ if operation.restores_id.is_some() => ("Rolled back.", "The rollback"),
        _ if trigger == "update" => ("Updated.", "The update"),
        _ => ("Deployed.", "The deployment"),
    };
    let ok = operation.status != "failed";
    let text = match operation.status.as_str() {
        "succeeded" => done.to_owned(),
        "cancelled" => format!("{what} was cancelled."),
        // The page says why under its header, for as long as that is so.
        _ => format!("{what} failed."),
    };

    Outcome {
        uuid: operation.uuid,
        ok,
        text,
    }
}

async fn of_backup(backup: Copied) -> laravel::Result<Outcome> {
    let lacks_a_copy = BackupCopy::query()
        .filter(BackupCopy::backup_id.eq(backup.id))
        .filter(BackupCopy::status.ne("succeeded"))
        .exists()
        .await?;
    let is_whole = !lacks_a_copy && backup.left.is_none();
    let is_good = backup.status == "succeeded";

    Ok(Outcome {
        uuid: backup.uuid,
        ok: is_good && is_whole,
        text: match (is_good, is_whole) {
            (true, true) => "Backed up.".into(),
            (true, false) => "Backed up, but not completely. The Backups tab says what is missing.".into(),
            _ => match reason(backup.failure.as_deref()) {
                Some(reason) => format!("The backup failed: {reason}"),
                None => "The backup failed. Its log says why.".into(),
            },
        },
    })
}
