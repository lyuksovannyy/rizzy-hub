use std::collections::HashSet;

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
use crate::models::{Backup, BackupCopy, Project, S3Destination, Service};
use crate::support::backup_identity::{Identity, Running};
use crate::support::backup_plans::{self, Settings, plan_of};
use crate::support::backup_standing::Board;
use crate::support::lists::{ListQuery, Paged, day_of};
use crate::support::{backup_uploads, backups, deploys};

#[derive(db::FromRow)]
struct Row {
    id: u64,
    uuid: Uuid,
    trigger: String,
    status: String,
    volumes: Option<String>,
    dumps: Option<String>,
    left: Option<String>,
    size_bytes: i64,
    identity: Option<db::Json<Identity>>,
    failure: Option<String>,
    created_at: Timestamp,
    finished_at: Option<Timestamp>,
}

/// One page of the service's backups, without their logs, each with where its copies went.
pub async fn page(asked: &ListQuery, service: &Service, hub: &Hub) -> laravel::Result<Paged<Value>> {
    let tz = &hub.timezone();
    let saved_file = service.compose_version();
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
                "succeeded" => Backup::is_good() & !Backup::is_partial(),
                // Every destination that had a copy was removed.
                "missing" => Backup::status.eq("succeeded") & !Backup::is_good(),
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
                Backup::left.expr(),
                Backup::size_bytes.expr(),
                Backup::identity.expr(),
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
        let held = copies.iter().filter(|copy| copy["status"] == "succeeded").count();
        let left = lines(row.left.as_deref());
        let (status, why) = match row.status.as_str() {
            "succeeded" if held == 0 => (
                "missing",
                Some("Every destination that had a copy was removed from the hub.".to_owned()),
            ),
            "succeeded" if held < copies.len() || !left.is_empty() => {
                ("partial", Some(left.join("; ")).filter(|left| !left.is_empty()))
            }
            status => (status, reason(row.failure.as_deref())),
        };
        let belongs = row.identity.as_ref().map(|identity| belongs(&identity.0, &saved_file));
        // An uploaded one is as old as its data, not as its upload.
        let from = row
            .identity
            .filter(|_| row.trigger == "upload")
            .map(|identity| json!({ "service": identity.0.service.name, "created_at": identity.0.created_at }));
        json!({
            "uuid": row.uuid,
            "trigger": row.trigger,
            "status": status,
            "reason": why,
            "size_bytes": row.size_bytes,
            "volumes": lines(row.volumes.as_deref()),
            "dumps": lines(row.dumps.as_deref()),
            "left": left,
            "from": from,
            "belongs": belongs,
            "can_store_again": row.trigger == "upload"
                && row.status == "failed"
                && backup_uploads::is_kept(hub, row.uuid),
            "created_at": row.created_at,
            "finished_at": row.finished_at,
            "day": day_of(row.created_at, tz),
            "copies": copies,
        })
    }))
}

/// What a backup is tied to: the repository or the hand-written Compose file it was made with, and
/// whether that file is still the saved one. A backup from before the hub kept that says nothing.
fn belongs(identity: &Identity, saved_file: &str) -> Value {
    let compose = Some(identity.compose.sha256.as_str()).filter(|hash| !hash.is_empty());

    json!({
        "service": identity.service.name,
        "project": identity.service.project,
        "repository": identity.git,
        "compose": compose.map(|hash| hash.chars().take(12).collect::<String>()),
        "is_saved_file": compose == Some(saved_file),
    })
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
    } else if let Some(reason) = nothing_to_back_up(&service, &Running::of(&service).await?) {
        inertia::flash("error", reason)?;
    } else if backups::start(&service, "manual", Hub::clone(&hub)).await?.is_some() {
        inertia::flash("toast", "Backing up…")?;
    } else {
        inertia::flash("error", deploys::busy_message(&service).await?)?;
    }

    Ok(Redirect::back())
}

/// Deletes a backup from every storage and from the list.
pub async fn destroy(hub: Section<Hub>, backup: Backup) -> laravel::Result<Redirect> {
    match backups::delete(&backup).await? {
        Ok(()) => {
            backup_uploads::let_go(&hub, backup.uuid).await;
            inertia::flash("toast", "Deleted the backup.")?;
        }
        Err(reason) => inertia::flash("error", format!("The backup was not deleted. {reason}"))?,
    }

    Ok(Redirect::back())
}

fn nothing_to_back_up(service: &Service, running: &Result<Running, String>) -> Option<String> {
    match running {
        Ok(running) if running.stack.backed_up_volumes().is_empty() => {
            Some("This service declares no named volumes, so there is nothing to back up.".into())
        }
        Ok(_) => None,
        Err(_) if service.is_blank() => Some(deploys::BLANK.into()),
        Err(error) => Some(format!("Could not read the Compose file: {error}")),
    }
}

/// What the Backups tab starts from: the plan that counts, what the project and the service itself
/// would give, how many backups count towards the number to keep, why none can be made, how well
/// it is backed up, and what a removal of the service would leave in the storages.
pub async fn plan(service: &Service, project: &Project, tz: &TimeZone) -> laravel::Result<Value> {
    let running = Running::of(service).await?;
    let mut plan = serde_json::to_value(plan_of(service, project))?;
    plan["project"] = serde_json::to_value(Settings::of(project))?;
    plan["own"] = serde_json::to_value(Settings::own(service))?;
    plan["nothing"] = json!(nothing_to_back_up(service, &running));
    plan["latest"] = json!(
        Backup::latest_restorable(service.id)
            .await?
            .map(|backup| json!({ "uuid": backup.uuid, "created_at": backup.created_at }))
    );
    plan["kept"] = json!(
        backup_plans::kept(&[service.id])
            .await?
            .get(&service.id)
            .copied()
            .unwrap_or_default()
    );

    plan["report"] = json!(Board::of(service, tz).await?.judge(service, &running));
    plan["stored"] = stored(service).await?;

    Ok(plan)
}

/// How many backups there are to lose sight of, uploaded ones too, and on which destinations.
pub(super) async fn stored(service: &Service) -> laravel::Result<Value> {
    let copies = BackupCopy::query()
        .filter(BackupCopy::status.eq("succeeded"))
        .filter(
            BackupCopy::backup_id.is_in(
                Backup::query()
                    .filter(Backup::service_id.eq(service.id))
                    .pluck(Backup::id)
                    .await?,
            ),
        )
        .get()
        .await?;
    let backups: HashSet<u64> = copies.iter().map(|copy| copy.backup_id).collect();
    let on: Vec<String> = S3Destination::by_priority()
        .await?
        .into_iter()
        .filter(|destination| copies.iter().any(|copy| copy.s3_destination_id == destination.id))
        .map(|destination| destination.name)
        .collect();

    Ok(json!({ "count": backups.len(), "on": on }))
}
