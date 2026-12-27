use laravel::config::Section;
use laravel::db;
use laravel::inertia;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::tz::TimeZone;
use serde_json::{Value, json};

use crate::config::hub::Hub;
use crate::http::handlers::operation_logs::{failed_with, failure, reason};
use crate::models::{Backup, BackupCopy, S3Destination, Service};
use crate::support::backup_identity::Running;
use crate::support::lists::{ListQuery, Paged, day_of};
use crate::support::{backups, deploys};

#[derive(db::FromRow)]
struct Row {
    id: u64,
    uuid: Uuid,
    trigger: String,
    status: String,
    volumes: Option<String>,
    dumps: Option<String>,
    size_bytes: i64,
    failure: Option<String>,
    created_at: Timestamp,
    finished_at: Option<Timestamp>,
}

/// One page of the service's backups, without their logs, each with where its copies went.
pub async fn page(asked: &ListQuery, service: &Service, tz: &TimeZone) -> laravel::Result<Paged<Value>> {
    let destinations = S3Destination::by_priority().await?;
    let page = asked
        .list(
            "service-backups",
            Backup::query().filter(Backup::service_id.eq(service.id)),
        )
        // Also the copies that failed, by where they should have gone and why they didn't.
        .search(|word| {
            let named = destinations
                .iter()
                .filter(|destination| destination.name.to_lowercase().contains(&word.to_lowercase()))
                .map(|destination| destination.id)
                .collect::<Vec<_>>();
            let copies = BackupCopy::query()
                .filter(BackupCopy::backup_id.eq(Backup::id))
                .filter(BackupCopy::s3_destination_id.is_in(named) | BackupCopy::detail.contains(word));
            db::exists(copies) | failed_with("backups", word)
        })
        .multi("status", |status| {
            Some(match status {
                "partial" => Backup::is_partial(),
                "succeeded" => Backup::status.eq("succeeded") & !Backup::is_partial(),
                _ => Backup::status.eq(status),
            })
        })
        .multi("trigger", |trigger| Some(Backup::trigger.eq(trigger)))
        .multi("destinations", |name| {
            let named: Vec<u64> = destinations.iter().filter(|d| d.name == name).map(|d| d.id).collect();
            let copies = BackupCopy::query()
                .filter(BackupCopy::backup_id.eq(Backup::id))
                .filter(BackupCopy::s3_destination_id.is_in(named))
                .filter(BackupCopy::status.eq("succeeded"));
            Some(db::exists(copies))
        })
        .date("created", Backup::created_at, tz)
        .sortable("created", Backup::created_at)
        .sortable("size", Backup::size_bytes)
        .group_by_day("day", Backup::created_at, tz)
        .initially("-created", None)
        .rows::<Row>(
            Backup::id,
            (
                Backup::id.expr(),
                Backup::uuid.expr(),
                Backup::trigger.expr(),
                Backup::status.expr(),
                Backup::volumes.expr(),
                Backup::dumps.expr(),
                Backup::size_bytes.expr(),
                failure("backups").alias("failure"),
                Backup::created_at.expr(),
                Backup::finished_at.expr(),
            ),
        )
        .await?;
    let copies = BackupCopy::query()
        .filter(BackupCopy::backup_id.is_in(page.rows.iter().map(|row| row.id).collect::<Vec<_>>()))
        .get()
        .await?;

    Ok(page.map(|row| {
        let copies: Vec<_> = destinations
            .iter()
            .filter_map(|destination| {
                let copy = copies
                    .iter()
                    .find(|copy| copy.backup_id == row.id && copy.s3_destination_id == destination.id)?;
                Some(json!({
                    "destination": destination.name,
                    "status": copy.status,
                    "detail": copy.detail,
                }))
            })
            .collect();
        let partial = row.status == "succeeded" && copies.iter().any(|copy| copy["status"] != "succeeded");
        json!({
            "uuid": row.uuid,
            "trigger": row.trigger,
            "status": if partial { "partial" } else { &row.status },
            "reason": reason(row.failure.as_deref()),
            "size_bytes": row.size_bytes,
            "volumes": lines(row.volumes.as_deref()),
            "dumps": lines(row.dumps.as_deref()),
            "created_at": row.created_at,
            "finished_at": row.finished_at,
            "day": day_of(row.created_at, tz),
            "copies": copies,
        })
    }))
}

fn lines(text: Option<&str>) -> Vec<&str> {
    text.unwrap_or_default()
        .lines()
        .filter(|line| !line.is_empty())
        .collect()
}

/// Backs the service up now, whatever its schedule says.
pub async fn store(hub: Section<Hub>, service: Service) -> laravel::Result<Redirect> {
    if !backups::has_destinations().await? {
        inertia::flash("error", "Add an S3 destination before backing up.")?;
    } else if let Some(reason) = nothing_to_back_up(&service).await? {
        inertia::flash("error", reason)?;
    } else if backups::start(&service, "manual", Hub::clone(&hub)).await?.is_some() {
        inertia::flash("toast", "Backing up…")?;
    } else {
        inertia::flash("error", deploys::busy_message(&service).await?)?;
    }

    Ok(Redirect::back())
}

async fn nothing_to_back_up(service: &Service) -> laravel::Result<Option<String>> {
    Ok(match Running::of(service).await? {
        Ok(running) if running.stack.backed_up_volumes().is_empty() => {
            Some("This service declares no named volumes, so there is nothing to back up.".into())
        }
        Ok(_) => None,
        Err(error) => Some(format!("Could not read the Compose file: {error}")),
    })
}
