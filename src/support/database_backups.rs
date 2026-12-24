//! Backups of managed databases: an engine dump taken while the database runs, uploaded to every
//! S3 destination. Nothing stops, so these never cost downtime. Databases adopted from a Compose
//! file are backed up with their service instead.

use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::task;
use laravel::time::tz::TimeZone;

use crate::config::hub::Hub;
use crate::events::OperationKind;
use crate::models::{Database, DatabaseBackup};
use crate::support::backups::{self, human_size};
use crate::support::databases::{self, Action};
use crate::support::deploys::tail;
use crate::support::operations::{self, BEAT, CUT_OFF};

/// Not finished: about to start, or under way.
const ACTIVE: [&str; 2] = ["queued", "running"];

/// Managed, running databases inside their nightly window and not yet tried in it.
pub async fn due(tz: &TimeZone) -> laravel::Result<Vec<Database>> {
    let now = laravel::now();
    let mut due = Vec::new();

    let databases = Database::query()
        .filter(Database::service_id.is_null())
        .filter(Database::status.eq("running"))
        .get()
        .await?;
    for database in databases {
        let last = DatabaseBackup::query()
            .filter(DatabaseBackup::database_id.eq(database.id))
            .order_by(DatabaseBackup::id.desc())
            .first()
            .await?
            .map(|b| b.created_at);
        if backups::is_due(&database.backup_schedule, database.backup_hour, last, &now, tz) {
            due.push(database);
        }
    }

    Ok(due)
}

pub async fn busy(database: &Database) -> laravel::Result<bool> {
    Ok(running(database).await? || databases::is_busy(database))
}

/// Whether a backup of the database is under way.
pub async fn running(database: &Database) -> laravel::Result<bool> {
    recover().await?;

    DatabaseBackup::query()
        .filter(DatabaseBackup::database_id.eq(database.id))
        .filter(DatabaseBackup::status.is_in(ACTIVE))
        .exists()
        .await
}

/// Fails the backups whose hub process stopped before they finished, so they no longer block
/// their database.
pub async fn recover() -> laravel::Result<()> {
    let active = DatabaseBackup::query()
        .filter(DatabaseBackup::status.is_in(ACTIVE))
        .get()
        .await?;

    for mut backup in active {
        if operations::is_cut_off(backup.runner.as_deref(), backup.heartbeat_at, backup.updated_at) {
            let log = backup.log.take().unwrap_or_default();
            finish(&mut backup, Err(CUT_OFF.into()), log).await?;
        }
    }

    Ok(())
}

pub async fn create(database: &Database, trigger: &str) -> laravel::Result<DatabaseBackup> {
    let key = format!(
        "rizzy-hub/databases/{}/{}-{}.{}",
        database.container,
        laravel::now().format("%Y%m%d-%H%M%S"),
        laravel::str::random(4).to_ascii_lowercase(),
        database.kind().dump_extension()
    );

    create!(DatabaseBackup {
        database: database,
        trigger,
        status: "queued",
        key,
        runner: operations::runner(),
        heartbeat_at: laravel::now(),
    })
    .await
}

pub async fn start(database: &Database, trigger: &str, hub: Hub) -> laravel::Result<DatabaseBackup> {
    let backup = create(database, trigger).await?;
    let id = backup.id;
    task::background(async move { run(id, hub).await })?;

    Ok(backup)
}

pub async fn run(id: u64, hub: Hub) -> laravel::Result<()> {
    let runner = DatabaseBackup::find_or_fail(id).await?.runner;

    operations::alive(runner, BEAT, || beat(id), back_up(id, hub)).await
}

async fn beat(id: u64) -> laravel::Result<()> {
    let active = DatabaseBackup::query()
        .filter(DatabaseBackup::id.eq(id))
        .filter(DatabaseBackup::status.is_in(ACTIVE));
    update!(active {
        heartbeat_at: laravel::now()
    })
    .await?;

    Ok(())
}

async fn back_up(id: u64, hub: Hub) -> laravel::Result<()> {
    let mut backup = DatabaseBackup::find_or_fail(id).await?;
    let database = Database::find_or_fail(backup.database_id).await?;
    update!(backup { status: "running" }).await?;

    let workdir = hub.data_dir().join("backups").join(format!("database-{id}"));
    let dump = workdir.join(format!("dump.{}", database.kind().dump_extension()));
    let mut log = format!("▸ Dump {} ({})\n", database.name, database.kind().label());

    let outcome = async {
        tokio::fs::create_dir_all(&workdir).await.map_err(|e| e.to_string())?;
        let size = database.dump(&hub, &dump).await.map_err(|e| e.to_string())?;
        log.push_str(&format!("  {}\n", human_size(size)));
        let stored = backups::store(&[(backup.key.clone(), dump.clone())], &mut log).await?;
        update!(backup {
            size_bytes: size as i64,
            stored_on: Some(stored.on.join("\n")),
            missed: stored.missed(),
        })
        .await
        .map_err(|e| e.to_string())?;
        Ok(stored.refused)
    }
    .await;
    let _ = tokio::fs::remove_dir_all(&workdir).await;

    let succeeded = outcome.is_ok();
    if !finish(&mut backup, outcome, log).await? {
        tracing::warn!(backup = id, "A backup ended after it had been given up as cut off");
    } else if succeeded {
        prune(&database).await?;
    }

    Ok(())
}

/// The one way a backup ends. Answers false when it had already ended, because `recover` gave
/// it up; nothing changes then.
async fn finish(
    backup: &mut DatabaseBackup,
    outcome: Result<Vec<String>, String>,
    mut log: String,
) -> laravel::Result<bool> {
    if let Err(error) = &outcome {
        log.push_str(&format!("\n✗ {error}\n"));
    }
    let unfinished = DatabaseBackup::query()
        .filter(DatabaseBackup::id.eq(backup.id))
        .filter(DatabaseBackup::status.is_in(ACTIVE));
    let ended = update!(unfinished {
        status: if outcome.is_ok() { "succeeded" } else { "failed" },
        log: Some(tail(&log)),
        finished_at: laravel::now(),
    })
    .await?;
    if ended == 0 {
        return Ok(false);
    }
    backup.refresh().await?;
    if let Some(database) = Database::find(backup.database_id).await? {
        operations::announce(
            OperationKind::DatabaseBackup,
            Some(database.uuid),
            &database.name,
            &outcome,
        )
        .await;
    }

    Ok(true)
}

/// Keeps the newest `backup_keep` good dumps and deletes every finished one older than those.
pub async fn prune(database: &Database) -> laravel::Result<()> {
    let keep = database.backup_keep.max(1) as usize;
    let good = DatabaseBackup::query()
        .filter(DatabaseBackup::database_id.eq(database.id))
        .filter(DatabaseBackup::status.eq("succeeded"))
        .order_by(DatabaseBackup::id.desc())
        .get()
        .await?;
    let Some(oldest_kept) = good.get(keep - 1) else {
        return Ok(());
    };

    let expired = DatabaseBackup::query()
        .filter(DatabaseBackup::database_id.eq(database.id))
        .filter(DatabaseBackup::id.lt(oldest_kept.id))
        .filter(DatabaseBackup::status.is_in(["succeeded", "failed"]))
        .get()
        .await?;
    for backup in expired {
        if backups::forget(std::slice::from_ref(&backup.key)).await? {
            backup.delete().await?;
        }
    }

    Ok(())
}

/// Replaces the database's contents with the backup's dump, in the background.
pub async fn restore(database: &mut Database, backup: &DatabaseBackup, hub: Hub) -> laravel::Result<()> {
    databases::start(database, Action::Restore { backup_id: backup.id }, hub).await
}
