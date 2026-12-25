//! Backups of the hub itself: its database, its data directory (SSH and WireGuard keys, known
//! hosts) and its APP_KEY, sealed with the owner's recovery key and uploaded to every S3
//! destination. Without these, every service backup survives a dead hub but nothing could
//! decrypt the S3 credentials or reach the servers again.
//!
//! The hub holds only the recovery key's public half. Losing the secret half means these
//! backups can't be opened by anyone, the owner included.

use std::path::{Path, PathBuf};

use hub_ops::bundle::{self, Entry};
use hub_ops::database::{HUB_MARIADB_DUMP, HUB_MARIADB_LOAD};
use laravel::db::{self, Builder, Driver};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::task;
use serde::{Deserialize, Serialize};

use crate::config::hub::Hub;
use crate::events::OperationKind;
use crate::models::{Backup, DatabaseBackup, HubBackup, RecoveryKey, S3Destination};
use crate::support::backups::{self, human_size};
use crate::support::deploys::tail;
use crate::support::operations::{self, BEAT, CUT_OFF};

pub const PREFIX: &str = "rizzy-hub-self";

/// Names the newest bundle, so a restore on a fresh machine needs no listing of the bucket.
pub const LATEST: &str = "rizzy-hub-self/latest";

/// Not finished: about to start, or under way.
const ACTIVE: [&str; 2] = ["queued", "running"];

const MANIFEST: &str = "manifest.json";
const APP_KEY: &str = "app.key";
const DATA: &str = "data";

/// What a bundle says about itself.
#[derive(Debug, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u32,
    /// `sqlite` or `mariadb`.
    pub database: String,
    pub created_at: String,
}

pub async fn is_ready() -> laravel::Result<bool> {
    Ok(RecoveryKey::current().await?.is_some() && backups::has_destinations().await?)
}

pub async fn busy() -> laravel::Result<bool> {
    recover().await?;

    HubBackup::query()
        .filter(HubBackup::status.is_in(ACTIVE))
        .exists()
        .await
}

/// Fails the backups whose hub process stopped before they finished, so they no longer block
/// the next one.
pub async fn recover() -> laravel::Result<()> {
    let active = HubBackup::query().filter(HubBackup::status.is_in(ACTIVE)).get().await?;

    for backup in active {
        if operations::is_cut_off(backup.runner.as_deref(), backup.heartbeat_at, backup.updated_at) {
            give_up(backup).await?;
        }
    }

    Ok(())
}

/// Fails a cut-off backup, unless it showed a sign of life after `backup` was read.
pub async fn give_up(mut backup: HubBackup) -> laravel::Result<bool> {
    let as_seen = owned(&backup).filter(HubBackup::heartbeat_at.eq(backup.heartbeat_at));
    let log = backup.log.take().unwrap_or_default();

    finish(as_seen, &mut backup, Err(CUT_OFF.into()), log).await
}

/// The backup's row for as long as its runner has not finished it. Everything a running backup
/// writes to it goes through here.
fn owned(backup: &HubBackup) -> Builder<HubBackup> {
    HubBackup::query()
        .filter(HubBackup::id.eq(backup.id))
        .filter(HubBackup::runner.eq(backup.runner.clone()))
        .filter(HubBackup::status.is_in(ACTIVE))
}

/// Once a night at `HUB_BACKUP_HOUR`, like every other schedule.
pub async fn is_due(hub: &Hub) -> laravel::Result<bool> {
    if !is_ready().await? {
        return Ok(false);
    }
    let last = HubBackup::query()
        .order_by(HubBackup::id.desc())
        .first()
        .await?
        .map(|b| b.created_at);

    Ok(backups::is_due(
        "daily",
        hub.backup_hour,
        last,
        &laravel::now(),
        &hub.timezone(),
    ))
}

pub async fn create(trigger: &str) -> laravel::Result<HubBackup> {
    let key = RecoveryKey::current()
        .await?
        .ok_or_else(|| laravel::Error::msg("create a recovery key first"))?;
    let object = format!(
        "{PREFIX}/hub-{}-{}.tar.gz.age",
        laravel::now().format("%Y%m%d-%H%M%S"),
        laravel::str::random(4).to_ascii_lowercase()
    );

    create!(HubBackup {
        recovery_key: &key,
        trigger,
        status: "queued",
        key: object,
        runner: operations::runner(),
        heartbeat_at: laravel::now(),
    })
    .await
}

/// Records a backup if none is under way. Two that are recorded at the same moment, also by two
/// processes, agree like `backups::claim`: the older one stays.
pub async fn claim(trigger: &str) -> laravel::Result<Option<HubBackup>> {
    if busy().await? {
        return Ok(None);
    }

    let backup = create(trigger).await?;
    let overtaken = HubBackup::query()
        .filter(HubBackup::status.is_in(ACTIVE))
        .filter(HubBackup::id.lt(backup.id))
        .exists()
        .await?;
    if overtaken {
        backup.delete().await?;
        return Ok(None);
    }

    Ok(Some(backup))
}

/// Starts a backup without waiting for it. `None` when one is under way already.
pub async fn start(trigger: &str, hub: Hub) -> laravel::Result<Option<HubBackup>> {
    let Some(backup) = claim(trigger).await? else {
        return Ok(None);
    };
    let id = backup.id;
    task::background(async move { run(id, hub).await })?;

    Ok(Some(backup))
}

pub async fn run(id: u64, hub: Hub) -> laravel::Result<()> {
    let backup = HubBackup::find_or_fail(id).await?;
    let row = owned(&backup);

    operations::alive(backup.runner.clone(), BEAT, || beat(&row), back_up(backup, hub)).await
}

async fn beat(row: &Builder<HubBackup>) -> laravel::Result<()> {
    update!(row.clone() {
        heartbeat_at: laravel::now()
    })
    .await?;

    Ok(())
}

/// Asked before every step that stores something, so a backup that was given up stops.
async fn keep(backup: &HubBackup) -> Result<(), String> {
    operations::still_owned(&owned(backup)).await
}

async fn back_up(mut backup: HubBackup, hub: Hub) -> laravel::Result<()> {
    let id = backup.id;
    let queued = owned(&backup).filter(HubBackup::status.eq("queued"));
    if update!(queued { status: "running" }).await? == 0 {
        tracing::warn!(backup = id, "A backup did not start: it had been given up as cut off");
        return Ok(());
    }

    let workdir = hub.data_dir().join("backups").join(format!("hub-{id}"));
    let stage = workdir.join("stage");
    let mut log = String::new();
    let outcome = async {
        tokio::fs::create_dir_all(&stage).await.map_err(|e| e.to_string())?;
        let file = dump_database(&hub, &stage, &mut log).await?;
        seal_and_store(&backup, &hub, &workdir, &file, &mut log).await
    }
    .await;
    let _ = tokio::fs::remove_dir_all(&workdir).await;

    let succeeded = outcome.is_ok();
    if !finish(owned(&backup), &mut backup, outcome, log).await? {
        tracing::warn!(backup = id, "A backup ended after it had been given up as cut off");
    } else if succeeded {
        prune(hub.backup_keep).await?;
    }

    Ok(())
}

/// Seals what `stage` holds (the database dump named `database_file`) together with the APP_KEY
/// and the data directory, then uploads it and points `latest` at it. Returns a phrase for each
/// destination that did not take it.
pub async fn seal_and_store(
    backup: &HubBackup,
    hub: &Hub,
    workdir: &Path,
    database_file: &str,
    log: &mut String,
) -> Result<Vec<String>, String> {
    let stage = workdir.join("stage");
    let recipient = RecoveryKey::find_or_fail(backup.recovery_key_id)
        .await
        .map_err(|e| e.to_string())?
        .recipient;
    let app_key = laravel::config().app.key.clone().unwrap_or_default();
    let manifest = Manifest {
        format: 1,
        database: if database_file.ends_with(".sqlite") {
            "sqlite"
        } else {
            "mariadb"
        }
        .into(),
        created_at: laravel::now().to_string(),
    };
    write(&stage.join(APP_KEY), app_key.as_bytes()).await?;
    write(
        &stage.join(MANIFEST),
        &serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?,
    )
    .await?;

    log.push_str("▸ Seal with the recovery key\n");
    let data_dir = std::path::absolute(hub.data_dir()).map_err(|e| e.to_string())?;
    let sealed = workdir.join("hub.tar.gz.age");
    let skip = ["backups", "restores", "dumps", "builds"]
        .map(|dir| data_dir.join(dir))
        .to_vec();
    let size = {
        let (stage, sealed, database_file) = (stage.clone(), sealed.clone(), database_file.to_owned());
        tokio::task::spawn_blocking(move || {
            bundle::seal(
                &[
                    Entry {
                        name: MANIFEST,
                        path: &stage.join(MANIFEST),
                    },
                    Entry {
                        name: APP_KEY,
                        path: &stage.join(APP_KEY),
                    },
                    Entry {
                        name: &database_file,
                        path: &stage.join(&database_file),
                    },
                    Entry {
                        name: DATA,
                        path: &data_dir,
                    },
                ],
                &skip,
                &recipient,
                &sealed,
            )
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?
    };
    log.push_str(&format!("  {}\n", human_size(size)));

    // `latest` must not end up naming a backup that failed...
    keep(backup).await?;
    let pointer = workdir.join("latest");
    write(&pointer, backup.key.as_bytes()).await?;
    let stored = backups::store(&[(backup.key.clone(), sealed), (LATEST.to_owned(), pointer)], log).await?;

    update!(owned(backup) {
        size_bytes: size as i64,
        stored_on: Some(stored.on.join("\n")),
        missed: stored.missed(),
    })
    .await
    .map_err(|e| e.to_string())?;

    Ok(stored.refused)
}

/// Writes a consistent copy of the hub's own database into `stage` and returns its file name.
async fn dump_database(hub: &Hub, stage: &Path, log: &mut String) -> Result<String, String> {
    let connection = db::default_connection().map_err(|e| e.to_string())?;
    log.push_str("▸ Dump the hub's database\n");

    let file = match connection.driver() {
        Driver::Sqlite => {
            let file = "database.sqlite";
            let path = std::path::absolute(stage.join(file))
                .map_err(|e| e.to_string())?
                .display()
                .to_string();
            db::query!(connection, "VACUUM INTO {path}")
                .statement()
                .await
                .map_err(|e| e.to_string())?;
            file
        }
        Driver::MariaDb | Driver::MySql => {
            let file = "database.sql";
            hub.containers()
                .dump_with(&hub.db_container, HUB_MARIADB_DUMP, &stage.join(file))
                .await
                .map_err(|e| format!("{e} (is HUB_DB_CONTAINER={} right?)", hub.db_container))?;
            file
        }
        Driver::Postgres => return Err("The hub backs up SQLite and MariaDB databases only.".into()),
    };

    Ok(file.to_owned())
}

/// The one way a backup ends, whose row `unfinished` finds. Answers false when it had already
/// ended, because `recover` gave it up; nothing changes then.
async fn finish(
    unfinished: Builder<HubBackup>,
    backup: &mut HubBackup,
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
    operations::announce(OperationKind::HubBackup, None, "The hub", &outcome).await;

    Ok(true)
}

/// Keeps the newest `keep` good bundles. The one `latest` names is always among them.
pub async fn prune(keep: i64) -> laravel::Result<()> {
    let keep = keep.max(1) as usize;
    let good = HubBackup::query()
        .filter(HubBackup::status.eq("succeeded"))
        .order_by(HubBackup::id.desc())
        .get()
        .await?;
    let Some(oldest_kept) = good.get(keep - 1) else {
        return Ok(());
    };

    let expired = HubBackup::query()
        .filter(HubBackup::id.lt(oldest_kept.id))
        .filter(HubBackup::status.is_in(["succeeded", "failed"]))
        .get()
        .await?;
    for backup in expired {
        if backups::forget(std::slice::from_ref(&backup.key)).await? {
            backup.delete().await?;
        }
    }

    Ok(())
}

/// Fails every backup a restored database shows as unfinished, among them the hub backup that
/// was running when the bundle was made. The hub that ran them is gone, whatever their
/// heartbeat says, and it is no news to anyone.
pub async fn fail_restored() -> laravel::Result<()> {
    update!(HubBackup::query().filter(HubBackup::status.is_in(ACTIVE)) { status: "failed" }).await?;
    update!(Backup::query().filter(Backup::status.is_in(ACTIVE)) { status: "failed" }).await?;
    update!(DatabaseBackup::query().filter(DatabaseBackup::status.is_in(ACTIVE)) { status: "failed" }).await?;

    Ok(())
}

/// Where everything a restore needs comes from: one destination's bucket and keys.
pub struct Source {
    pub endpoint: String,
    pub bucket: String,
    pub region: String,
    pub access_key: String,
    pub secret_key: String,
    pub path_style: bool,
}

impl Source {
    pub fn of(destination: &S3Destination) -> Self {
        Self {
            endpoint: destination.endpoint.clone(),
            bucket: destination.bucket.clone(),
            region: destination.region.clone(),
            access_key: destination.access_key.clone(),
            secret_key: destination.secret_key.as_str().to_owned(),
            path_style: destination.path_style,
        }
    }
}

/// Downloads the bundle `object` names (or the newest) and opens it into `into`.
pub async fn download_and_open(
    source: &Source,
    object: Option<&str>,
    secret: &str,
    into: &Path,
) -> Result<Manifest, String> {
    let bucket = crate::support::s3::Bucket::new(
        &source.endpoint,
        source.path_style,
        &source.bucket,
        &source.region,
        &source.access_key,
        &source.secret_key,
    )
    .map_err(|e| e.to_string())?;
    tokio::fs::create_dir_all(into).await.map_err(|e| e.to_string())?;

    let object = match object {
        Some(object) => object.to_owned(),
        None => {
            let pointer = into.join("latest");
            bucket.download(LATEST, &pointer).await.map_err(|e| e.to_string())?;
            tokio::fs::read_to_string(&pointer)
                .await
                .map_err(|e| e.to_string())?
                .trim()
                .to_owned()
        }
    };
    let sealed = into.join("hub.tar.gz.age");
    bucket.download(&object, &sealed).await.map_err(|e| e.to_string())?;

    let opened = into.join("opened");
    let (sealed_path, secret, opened_dir) = (sealed.clone(), secret.to_owned(), opened.clone());
    tokio::task::spawn_blocking(move || bundle::open(&sealed_path, &secret, &opened_dir))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;

    let manifest = bundle::read_entry(&opened, MANIFEST).map_err(|e| e.to_string())?;
    serde_json::from_str(&manifest).map_err(|e| format!("not a hub backup: {e}"))
}

/// The APP_KEY the bundle was made with.
pub fn app_key(opened: &Path) -> Result<String, String> {
    bundle::read_entry(opened, APP_KEY)
        .map(|key| key.trim().to_owned())
        .map_err(|e| e.to_string())
}

/// Copies the bundle's data directory over `data_dir`, keeping file modes.
pub fn restore_data_dir(opened: &Path, data_dir: &Path) -> Result<usize, String> {
    copy_tree(&opened.join(DATA), data_dir).map_err(|e| e.to_string())
}

/// Loads the bundle's database dump into the hub's database. For SQLite the file is swapped in
/// place, so no query may have run on this process's connection before.
pub async fn restore_database(manifest: &Manifest, opened: &Path, hub: &Hub) -> Result<(), String> {
    match manifest.database.as_str() {
        "sqlite" => {
            let target = sqlite_file().ok_or("DATABASE_URL does not name a SQLite file")?;
            if let Some(dir) = target.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            for suffix in ["-wal", "-shm"] {
                let _ = std::fs::remove_file(format!("{}{suffix}", target.display()));
            }
            let staged = target.with_extension("restoring");
            std::fs::copy(opened.join("database.sqlite"), &staged).map_err(|e| e.to_string())?;
            std::fs::rename(&staged, &target).map_err(|e| e.to_string())
        }
        "mariadb" => hub
            .containers()
            .load(&hub.db_container, HUB_MARIADB_LOAD, &opened.join("database.sql"))
            .await
            .map(drop)
            .map_err(|e| format!("{e} (is HUB_DB_CONTAINER={} running?)", hub.db_container)),
        other => Err(format!("unknown database kind {other}")),
    }
}

/// Puts `APP_KEY=…` into an env file, replacing the line that is there.
pub fn write_app_key(env_file: &Path, key: &str) -> Result<(), String> {
    let current = std::fs::read_to_string(env_file).unwrap_or_default();
    let line = format!("APP_KEY={key}");
    let mut replaced = false;
    let mut lines: Vec<String> = current
        .lines()
        .map(|l| {
            if l.trim_start().starts_with("APP_KEY=") {
                replaced = true;
                line.clone()
            } else {
                l.to_owned()
            }
        })
        .collect();
    if !replaced {
        lines.push(line);
    }

    std::fs::write(env_file, lines.join("\n") + "\n").map_err(|e| e.to_string())
}

fn sqlite_file() -> Option<PathBuf> {
    let config = laravel::config();
    let connection = config.database.connections.get(&config.database.default)?;
    let laravel::config::database::Source::Url(url) = &connection.source else {
        return None;
    };
    let path = url.strip_prefix("sqlite://").or_else(|| url.strip_prefix("sqlite:"))?;
    let path = path.split('?').next()?;

    (!path.is_empty() && path != ":memory:").then(|| PathBuf::from(path))
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<usize> {
    std::fs::create_dir_all(to)?;
    let mut copied = 0;

    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copied += copy_tree(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
            copied += 1;
        }
    }

    Ok(copied)
}

async fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    tokio::fs::write(path, bytes).await.map_err(|e| e.to_string())
}
