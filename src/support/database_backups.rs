//! Backups of managed databases: an engine dump taken while the database runs, uploaded to every
//! S3 destination. Nothing stops, so these never cost downtime. Databases adopted from a Compose
//! file are backed up with their service instead.

use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::task;
use laravel::time::tz::TimeZone;

use crate::config::hub::Hub;
use crate::models::{Database, DatabaseBackup};
use crate::support::backups::{self, human_size};
use crate::support::databases::{self, Action};
use crate::support::deploys::tail;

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
    let backing_up = DatabaseBackup::query()
        .filter(DatabaseBackup::database_id.eq(database.id))
        .filter(DatabaseBackup::status.is_in(["queued", "running"]))
        .exists()
        .await?;

    Ok(backing_up || databases::is_busy(database))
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
        Ok::<_, String>((size, stored))
    }
    .await;
    let _ = tokio::fs::remove_dir_all(&workdir).await;

    match outcome {
        Ok((size, stored)) => {
            update!(backup {
                status: "succeeded",
                size_bytes: size as i64,
                stored_on: Some(stored.join("\n")),
                log: Some(tail(&log)),
                finished_at: laravel::now(),
            })
            .await?;
            prune(&database).await
        }
        Err(error) => {
            log.push_str(&format!("\n✗ {error}\n"));
            update!(backup {
                status: "failed",
                log: Some(tail(&log)),
                finished_at: laravel::now(),
            })
            .await
        }
    }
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
