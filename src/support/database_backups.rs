//! Backups of managed databases: an engine dump taken while the database runs, uploaded to every
//! S3 destination. Nothing stops, so these never cost downtime. Databases adopted from a Compose
//! file are backed up with their service instead.

use laravel::db::Builder;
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
    Ok(running(database).await?
        || Database::find(database.id)
            .await?
            .is_some_and(|now| databases::is_busy(&now)))
}

/// Whether a backup of the database is under way.
pub async fn running(database: &Database) -> laravel::Result<bool> {
    recover().await?;

    under_way(database.id).exists().await
}

/// The backups of a database that are under way, or about to be.
pub(crate) fn under_way(database_id: u64) -> Builder<DatabaseBackup> {
    DatabaseBackup::query()
        .filter(DatabaseBackup::database_id.eq(database_id))
        .filter(DatabaseBackup::status.is_in(ACTIVE))
}

/// Fails the backups whose hub process stopped before they finished, so they no longer block
/// their database.
pub async fn recover() -> laravel::Result<()> {
    let active = DatabaseBackup::query()
        .filter(DatabaseBackup::status.is_in(ACTIVE))
        .get()
        .await?;

    for backup in active {
        if operations::is_cut_off(backup.runner.as_deref(), backup.heartbeat_at, backup.updated_at) {
            give_up(backup).await?;
        }
    }

    Ok(())
}

/// Fails a cut-off backup, unless it showed a sign of life after `backup` was read.
pub async fn give_up(mut backup: DatabaseBackup) -> laravel::Result<bool> {
    let as_seen = owned(&backup).filter(DatabaseBackup::heartbeat_at.eq(backup.heartbeat_at));
    let log = backup.log.take().unwrap_or_default();

    finish(as_seen, &mut backup, Err(CUT_OFF.into()), log).await
}

/// The backup's row for as long as its runner has not finished it. Everything a running backup
/// writes to it goes through here.
fn owned(backup: &DatabaseBackup) -> Builder<DatabaseBackup> {
    DatabaseBackup::query()
        .filter(DatabaseBackup::id.eq(backup.id))
        .filter(DatabaseBackup::runner.eq(backup.runner.clone()))
        .filter(DatabaseBackup::status.is_in(ACTIVE))
}

pub async fn create(database: &Database, trigger: &str) -> laravel::Result<DatabaseBackup> {
    let key = format!(
        "rizzy-hub/databases/{}/{}-{}.{}",
        database.container,
        laravel::now().format("%Y%m%d-%H%M%S"),
        laravel::str::random(4).to_ascii_lowercase(),
        extension(database)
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

/// Only databases the hub runs come here, and each of those has a dump.
fn extension(database: &Database) -> &'static str {
    database.dump_extension().unwrap_or("dump")
}

/// Whether the database can be dumped now, whatever it was when the caller read it: the nightly
/// run takes hours. That run also skips one that doesn't run, because a restore that failed
/// halfway leaves contents that must not push out a good backup.
async fn can_be_dumped(database_id: u64, trigger: &str) -> laravel::Result<bool> {
    Ok(Database::find(database_id)
        .await?
        .is_some_and(|now| !databases::is_busy(&now) && (trigger != "schedule" || now.status == "running")))
}

/// Records a backup if nothing else is going on with the database. Two that are recorded at the
/// same moment, also by two processes, agree like `backups::claim`: the older one stays. An
/// operation on the database doesn't start once the backup is recorded, see `databases::start`,
/// and one that started just before is seen by looking again.
pub async fn claim(database: &Database, trigger: &str) -> laravel::Result<Option<DatabaseBackup>> {
    if running(database).await? || !can_be_dumped(database.id, trigger).await? {
        return Ok(None);
    }

    let backup = create(database, trigger).await?;
    let overtaken = under_way(database.id)
        .filter(DatabaseBackup::id.lt(backup.id))
        .exists()
        .await?;
    if overtaken || !can_be_dumped(database.id, trigger).await? {
        backup.delete().await?;
        return Ok(None);
    }

    Ok(Some(backup))
}

/// Starts a backup without waiting for it. `None` when something else is going on with the
/// database.
pub async fn start(database: &Database, trigger: &str, hub: Hub) -> laravel::Result<Option<DatabaseBackup>> {
    let Some(backup) = claim(database, trigger).await? else {
        return Ok(None);
    };
    let id = backup.id;
    task::background(async move { run(id, hub).await })?;

    Ok(Some(backup))
}

pub async fn run(id: u64, hub: Hub) -> laravel::Result<()> {
    let backup = DatabaseBackup::find_or_fail(id).await?;
    let row = owned(&backup);

    operations::alive(backup.runner.clone(), BEAT, || beat(&row), back_up(backup, hub)).await
}

async fn beat(row: &Builder<DatabaseBackup>) -> laravel::Result<()> {
    update!(row.clone() {
        heartbeat_at: laravel::now()
    })
    .await?;

    Ok(())
}

async fn back_up(mut backup: DatabaseBackup, hub: Hub) -> laravel::Result<()> {
    let id = backup.id;
    let database = Database::find_or_fail(backup.database_id).await?;
    let queued = owned(&backup).filter(DatabaseBackup::status.eq("queued"));
    if update!(queued { status: "running" }).await? == 0 {
        tracing::warn!(backup = id, "A backup did not start: it had been given up as cut off");
        return Ok(());
    }

    let workdir = hub.data_dir().join("backups").join(format!("database-{id}"));
    let dump = workdir.join(format!("dump.{}", extension(&database)));
    let mut log = format!("▸ Dump {} ({})\n", database.name, database.engine_label());

    let outcome = async {
        tokio::fs::create_dir_all(&workdir).await.map_err(|e| e.to_string())?;
        let size = database.dump(&hub, &dump).await.map_err(|e| e.to_string())?;
        log.push_str(&format!("  {}\n", human_size(size)));
        let files = [(backup.key.clone(), dump.clone())];
        let stored = backups::store(&files, &mut log, &owned(&backup)).await?;
        update!(owned(&backup) {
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
    if !finish(owned(&backup), &mut backup, outcome, log).await? {
        tracing::warn!(backup = id, "A backup ended after it had been given up as cut off");
    } else if succeeded {
        prune(&database).await?;
    }

    Ok(())
}

/// The one way a backup ends, whose row `unfinished` finds. Answers false when it had already
/// ended, because `recover` gave it up; nothing changes then.
async fn finish(
    unfinished: Builder<DatabaseBackup>,
    backup: &mut DatabaseBackup,
    outcome: Result<Vec<String>, String>,
    mut log: String,
) -> laravel::Result<bool> {
    if let Err(error) = &outcome {
        log.push_str(&format!("\n✗ {error}\n"));
    }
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

/// Replaces the database's contents with the backup's dump, in the background. Answers false when
/// another operation has the database.
pub async fn restore(database: &mut Database, backup: &DatabaseBackup, hub: Hub) -> laravel::Result<bool> {
    databases::start(database, Action::Restore { backup_id: backup.id }, hub).await
}
