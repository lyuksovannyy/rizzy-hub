//! Backups and restores of a service's volumes.
//!
//! A backup stops the service's running containers, exports each volume it owns into a gzipped
//! archive on the hub's disk, starts the containers again, and only then uploads the archives
//! to every S3 destination in priority order. The service is down for the copy, never for a
//! slow upload. Databases adopted from the service's Compose file are also dumped first, while
//! they still run, so a backup holds an engine-level copy next to the raw volume. Background
//! work like deploys: a backup cut short by a restart is simply retried by the next scheduled run.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use hub_ops::{Action as ContainerAction, Containers, Engine};
use laravel::db::{Builder, Json};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::task;
use laravel::time::tz::TimeZone;
use laravel::time::{Timestamp, ToSpan, ZonedDateTime};

use crate::config::hub::Hub;
use crate::events::OperationKind;
use crate::models::{
    Backup, BackupCopy, Database, DatabaseBackup, Deployment, Project, S3Destination, Server, Service,
};
use crate::support::backup_identity::{DumpedDatabase, Identity, Running};
use crate::support::backup_plans::{self, plan_of};
use crate::support::database_backups;
use crate::support::deploys::{self, Trigger, tail};
use crate::support::nightly;
use crate::support::operations::{self, BEAT};
use crate::support::registry::Reference;
use crate::support::rollout_recovery;

/// Not finished: about to start, or under way.
const ACTIVE: [&str; 2] = ["queued", "running"];

/// The backup's `Identity`, in the folder it is made in.
const MANIFEST: &str = "manifest.json";

const CUT_OFF: &str = "The hub restarted before this backup finished. Containers it had stopped may still be down: \
                       deploy the service to start them.";

pub async fn has_destinations() -> laravel::Result<bool> {
    S3Destination::query().exists().await
}

/// Whether the service is being backed up, or anything else is going on with it.
pub async fn busy(service: &Service) -> laravel::Result<bool> {
    deploys::busy(service).await
}

/// Whether a backup of the service is under way.
pub async fn running(service: &Service) -> laravel::Result<bool> {
    recover().await?;

    is_under_way(service.id).await
}

/// Whether a backup has the service's containers right now, or is about to.
pub(crate) async fn is_under_way(service_id: u64) -> laravel::Result<bool> {
    Backup::query()
        .filter(Backup::service_id.eq(service_id))
        .filter(Backup::status.is_in(ACTIVE))
        .exists()
        .await
}

/// Fails the backups whose hub process stopped before they finished, so they no longer block
/// their service.
pub async fn recover() -> laravel::Result<()> {
    let active = Backup::query().filter(Backup::status.is_in(ACTIVE)).get().await?;

    for backup in active {
        if operations::is_cut_off(backup.runner.as_deref(), backup.heartbeat_at, backup.updated_at) {
            give_up(backup).await?;
        }
    }

    Ok(())
}

/// Fails a cut-off backup, unless it showed a sign of life after `backup` was read.
pub async fn give_up(mut backup: Backup) -> laravel::Result<bool> {
    let as_seen = owned(&backup).filter(Backup::heartbeat_at.eq(backup.heartbeat_at));
    let log = backup.log.take().unwrap_or_default();

    finish(as_seen, &mut backup, Err(CUT_OFF.into()), log).await
}

/// The backup's row for as long as its runner has not finished it. Everything a running backup
/// writes to it goes through here.
fn owned(backup: &Backup) -> Builder<Backup> {
    Backup::query()
        .filter(Backup::id.eq(backup.id))
        .filter(Backup::runner.eq(backup.runner.clone()))
        .filter(Backup::status.is_in(ACTIVE))
}

/// The services whose plan says a backup is due: opted in, running, owning at least one volume,
/// inside their nightly window, and not yet tried in it. A failed attempt counts, so a broken
/// backup is retried the next night rather than every few minutes; an uploaded one doesn't.
pub async fn due(tz: &TimeZone) -> laravel::Result<Vec<Service>> {
    let mut due = Vec::new();
    let now = laravel::now();
    let projects: HashMap<u64, Project> = Project::query()
        .get()
        .await?
        .into_iter()
        .map(|project| (project.id, project))
        .collect();

    for service in Service::query().filter(Service::status.eq("running")).get().await? {
        let Some(project) = projects.get(&service.project_id) else {
            continue;
        };
        let plan = plan_of(&service, project);
        if !plan.enabled {
            continue;
        }

        let last = Backup::query()
            .filter(Backup::service_id.eq(service.id))
            .filter(Backup::was_made_here())
            .order_by(Backup::id.desc())
            .first()
            .await?
            .map(|b| b.created_at);
        if !is_due(&plan.settings.schedule, plan.settings.hour, last, &now, tz) {
            continue;
        }
        if let Ok(running) = Running::of(&service).await?
            && !running.stack.backed_up_volumes().is_empty()
        {
            due.push(service);
        }
    }

    Ok(due)
}

/// Whether a schedule with backups at `hour` (local to `tz`) wants one now, given the last attempt.
pub fn is_due(schedule: &str, hour: i64, last: Option<Timestamp>, now: &ZonedDateTime, tz: &TimeZone) -> bool {
    let Some(interval) = interval_hours(schedule) else {
        return false;
    };
    let Some(window) = nightly::window(hour, now, tz).filter(|window| window.contains(&now.timestamp())) else {
        return false;
    };

    // A weekly backup is due on the first night a week has passed since the last one...
    let since = window.start - (interval - 24).hours();
    last.is_none_or(|last| last < since)
}

pub fn interval_hours(schedule: &str) -> Option<i64> {
    match schedule {
        "daily" => Some(24),
        "weekly" => Some(24 * 7),
        _ => None,
    }
}

/// Where `store` put its files, by destination name.
pub struct Stored {
    pub on: Vec<String>,
    /// One phrase for each destination that did not take them all.
    pub refused: Vec<String>,
}

impl Stored {
    /// `refused` as a backup's row keeps it, a line each.
    pub fn missed(&self) -> Option<String> {
        a_line_each(&self.refused)
    }
}

fn a_line_each(phrases: &[String]) -> Option<String> {
    let lines: Vec<String> = phrases
        .iter()
        .map(|phrase| phrase.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();

    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// Uploads every file to every destination in priority order. No destination taking all of them
/// is an error. Stops before the next file once `owned`, the query for the backup's row, no longer
/// finds it: an upload can take hours, and the backup may have been given up meanwhile.
pub async fn store<M>(files: &[(String, PathBuf)], log: &mut String, owned: &Builder<M>) -> Result<Stored, String> {
    let destinations = S3Destination::by_priority().await.map_err(|e| e.to_string())?;
    if destinations.is_empty() {
        return Err("No S3 destination is configured.".into());
    }

    let mut stored = Stored {
        on: Vec::new(),
        refused: Vec::new(),
    };
    for destination in destinations {
        operations::still_owned(owned).await?;
        log.push_str(&format!("▸ Upload to {}\n", destination.name));
        let result = async {
            let bucket = destination.client().map_err(|e| e.to_string())?;
            for (key, path) in files {
                operations::still_owned(owned).await?;
                bucket.upload(key, path).await.map_err(|e| e.to_string())?;
            }
            Ok::<_, String>(())
        }
        .await;
        match result {
            Ok(()) => stored.on.push(destination.name),
            Err(error) => {
                log.push_str(&format!("  ! {error}\n"));
                stored.refused.push(no_copy_on(&destination.name, &error));
            }
        }
    }

    operations::still_owned(owned).await?;
    if stored.on.is_empty() {
        return Err("No destination accepted the backup.".into());
    }
    Ok(stored)
}

fn no_copy_on(destination: &str, error: &str) -> String {
    format!("{destination} has no copy ({error})")
}

/// Downloads every key into its file from the first destination, by priority, that has them all.
pub async fn fetch(files: &[(String, PathBuf)], log: &mut String) -> Result<u64, String> {
    for destination in S3Destination::by_priority().await.map_err(|e| e.to_string())? {
        log.push_str(&format!("▸ Download from {}\n", destination.name));
        let result = async {
            let bucket = destination.client().map_err(|e| e.to_string())?;
            let mut total = 0;
            for (key, path) in files {
                total += bucket.download(key, path).await.map_err(|e| e.to_string())?;
            }
            Ok::<_, String>(total)
        }
        .await;
        match result {
            Ok(size) => {
                log.push_str(&format!("  {}\n", human_size(size)));
                return Ok(size);
            }
            Err(error) => log.push_str(&format!("  ! {error}\n")),
        }
    }

    Err("No destination could provide this backup.".into())
}

/// Deletes the keys from every destination. False when one couldn't be reached, so the caller
/// keeps its record and tries again on the next prune.
pub async fn forget(keys: &[String]) -> laravel::Result<bool> {
    let mut all_gone = true;

    for destination in S3Destination::by_priority().await? {
        let Ok(bucket) = destination.client() else {
            all_gone = false;
            continue;
        };
        for key in keys {
            if bucket.delete(key).await.is_err() {
                all_gone = false;
            }
        }
    }

    Ok(all_gone)
}

/// Records a backup with one pending copy per destination, in priority order.
pub async fn create(service: &Service, trigger: &str) -> laravel::Result<Backup> {
    let prefix = format!(
        "rizzy-hub/{}/{}-{}",
        service.app_name,
        laravel::now().format("%Y%m%d-%H%M%S"),
        laravel::str::random(4).to_ascii_lowercase()
    );
    let backup = create!(Backup {
        service: service,
        trigger,
        status: "queued",
        prefix,
        runner: operations::runner(),
        heartbeat_at: laravel::now(),
    })
    .await?;

    for destination in S3Destination::by_priority().await? {
        create!(BackupCopy {
            backup: &backup,
            s3_destination: &destination,
            status: "queued",
        })
        .await?;
    }

    Ok(backup)
}

/// Records a backup if nothing else is going on with the service. The web server and the
/// scheduler agree on one like `deploys::claim`: each looks again once its own row is there, and
/// the older one stays. The nightly run lists its services hours before the last one's turn, so
/// it skips one that was switched off since or no longer runs: a restore that failed halfway
/// leaves contents that must not push out a good backup.
pub async fn claim(service: &Service, trigger: &str) -> laravel::Result<Option<Backup>> {
    let _handover = deploys::HANDOVER.lock().await;
    if busy(service).await? {
        return Ok(None);
    }
    if trigger == "schedule" {
        let Some(now) = Service::find(service.id).await? else {
            return Ok(None);
        };
        if now.status != "running" || !backup_plans::load(&now).await?.enabled {
            return Ok(None);
        }
    }

    let backup = create(service, trigger).await?;
    let overtaken = Backup::query()
        .filter(Backup::service_id.eq(service.id))
        .filter(Backup::status.is_in(ACTIVE))
        .filter(Backup::id.lt(backup.id))
        .exists()
        .await?;
    if overtaken {
        backup.delete().await?;
        return Ok(None);
    }

    Ok(Some(backup))
}

/// Starts a backup without waiting for it. `None` when something else is going on with the
/// service.
pub async fn start(service: &Service, trigger: &str, hub: Hub) -> laravel::Result<Option<Backup>> {
    let Some(backup) = claim(service, trigger).await? else {
        return Ok(None);
    };
    let id = backup.id;
    // Boxed, because handing a future this large over takes its size from the stack several times...
    task::background(Box::pin(run(id, hub)))?;

    Ok(Some(backup))
}

/// Backs up, then does the deploy that waited for it.
pub async fn run(id: u64, hub: Hub) -> laravel::Result<()> {
    let backup = Backup::find_or_fail(id).await?;
    let (row, service_id) = (owned(&backup), backup.service_id);

    // Boxed, or whoever hands `run` over to the background needs room for all of it on the stack...
    let work = Box::pin(back_up(backup.clone(), hub.clone()));
    let outcome = operations::alive(backup.runner, BEAT, || beat(&row), work).await;
    deploys::run_waiting(service_id, hub).await?;

    outcome
}

async fn beat(row: &Builder<Backup>) -> laravel::Result<()> {
    update!(row.clone() {
        heartbeat_at: laravel::now()
    })
    .await?;

    Ok(())
}

/// Asked before every step that changes something, so a backup that was given up stops.
async fn keep(backup: &Backup) -> Result<(), String> {
    operations::still_owned(&owned(backup)).await
}

async fn back_up(mut backup: Backup, hub: Hub) -> laravel::Result<()> {
    let id = backup.id;
    // Another process may have started an operation just before this backup was recorded. New
    // ones see the backup and wait or are refused...
    while deploys::is_under_way(backup.service_id).await? {
        task::sleep(Duration::from_secs(1)).await;
    }
    let service = Service::find_or_fail(backup.service_id).await?;
    let queued = owned(&backup).filter(Backup::status.eq("queued"));
    if update!(queued { status: "running" }).await? == 0 {
        tracing::warn!(backup = id, "A backup did not start: it had been given up as cut off");
        return Ok(());
    }

    let workdir = hub.data_dir().join("backups").join(id.to_string());
    let mut log = String::new();
    let outcome = archive_and_upload(&service, &hub, &mut backup, &workdir, &mut log).await;
    let _ = tokio::fs::remove_dir_all(&workdir).await;

    let succeeded = outcome.is_ok();
    if !finish(owned(&backup), &mut backup, outcome, log).await? {
        tracing::warn!(backup = id, "A backup ended after it had been given up as cut off");
    } else if succeeded {
        prune(&service).await?;
    }

    Ok(())
}

/// The one way a backup ends, whose row `unfinished` finds. Answers false when it had already
/// ended, because `recover` gave it up; nothing changes then.
async fn finish(
    unfinished: Builder<Backup>,
    backup: &mut Backup,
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

    if backup.status == "failed" {
        let unfinished = BackupCopy::query()
            .filter(BackupCopy::backup_id.eq(backup.id))
            .filter(BackupCopy::status.is_in(ACTIVE));
        update!(unfinished { status: "failed" }).await?;
    }
    if let Some(service) = Service::find(backup.service_id).await? {
        operations::announce(OperationKind::Backup, Some(service.uuid), &service.name, &outcome).await;
    }

    Ok(true)
}

async fn archive_and_upload(
    service: &Service,
    hub: &Hub,
    backup: &mut Backup,
    workdir: &Path,
    log: &mut String,
) -> Result<Vec<String>, String> {
    let running = Running::of(service).await.map_err(|e| e.to_string())??;
    let volumes = running.stack.backed_up_volumes();
    if volumes.is_empty() {
        return Err("The Compose file declares no named volumes, so there is nothing to back up.".into());
    }

    let containers = deploys::containers(service, hub).await.map_err(|e| e.to_string())?;
    all_there(&containers, &volumes).await?;

    tokio::fs::create_dir_all(workdir.join("dumps"))
        .await
        .map_err(|e| e.to_string())?;
    let dumps = dump_databases(&running, hub, workdir, log).await?;
    let (archived, mut left) = archive(&containers, service, backup, &volumes, workdir, log).await?;

    let uploaded = async {
        let files: Vec<&str> = dumps
            .iter()
            .map(|dump| dump.file.trim_start_matches("dumps/"))
            .collect();
        let files = files.join("\n");
        let size = archived.iter().map(|(_, size)| size).sum::<u64>() + dumps.iter().map(|dump| dump.size).sum::<u64>();
        let identity = Identity::of(&running, &archived, dumps, backup.created_at)
            .await
            .map_err(|e| e.to_string())?;
        let manifest = serde_json::to_vec_pretty(&identity).map_err(|e| e.to_string())?;
        tokio::fs::write(workdir.join(MANIFEST), manifest)
            .await
            .map_err(|e| e.to_string())?;
        update!(owned(backup) {
            volumes: Some(volumes.join("\n")),
            dumps: Some(files).filter(|files| !files.is_empty()),
            size_bytes: size as i64,
            identity: Some(Json(identity)),
            left: a_line_each(&left),
            log: Some(tail(log)),
        })
        .await
        .map_err(|e| e.to_string())?;
        keep(backup).await?;
        backup.refresh().await.map_err(|e| e.to_string())?;

        upload(backup, workdir, log).await
    }
    .await;
    left.extend(uploaded.map_err(|error| and_down(error, &left))?);

    Ok(left)
}

/// Refuses a volume the machine doesn't have. Some engines would make it on the way to its export,
/// and an empty archive would pass for a good backup and push out a real one.
async fn all_there(containers: &Containers, volumes: &[String]) -> Result<(), String> {
    for volume in volumes {
        if containers.volume(volume).await.map_err(|e| e.to_string())?.is_none() {
            return Err(format!(
                "The machine has no volume {volume}, so its data can't be backed up. Deploy the service first."
            ));
        }
    }

    Ok(())
}

/// A backup's error, with the containers that did not start again: those matter more.
fn and_down(error: String, down: &[String]) -> String {
    if down.is_empty() {
        return error;
    }

    format!("{error}; {}", down.join("; "))
}

/// Dumps every database the hub adopted from this service's Compose file, while it still runs.
/// Its volume is archived as well: a stopped container's files are consistent and restore as is,
/// while the dump survives an engine upgrade and can be loaded anywhere. One that was only added
/// to the saved file has no container yet.
async fn dump_databases(
    running: &Running,
    hub: &Hub,
    workdir: &Path,
    log: &mut String,
) -> Result<Vec<DumpedDatabase>, String> {
    let databases = Database::query()
        .filter(Database::service_id.eq(running.service.id))
        .get()
        .await
        .map_err(|e| e.to_string())?;
    let mut dumps = Vec::new();

    for mut database in databases {
        let stack = &running.stack;
        // What the container runs, not what the saved file made of it since...
        let Some((service, engine)) = stack
            .services
            .iter()
            .find(|service| stack.container_name(&service.name) == database.container)
            .and_then(|service| Some((service, Engine::detect(&service.image)?)))
        else {
            log.push_str(&format!(
                "▸ {} is not deployed, so there is nothing to dump\n",
                database.name
            ));
            continue;
        };
        engine.key().clone_into(&mut database.engine);
        let Some(extension) = engine.dump_extension() else {
            log.push_str(&format!("▸ {} is copied with its volume\n", database.name));
            continue;
        };
        let file = format!("{}.{extension}", database.name);
        log.push_str(&format!("▸ Dump {} ({})\n", database.name, database.engine_label()));
        let size = database
            .dump(hub, &workdir.join("dumps").join(&file))
            .await
            .map_err(|e| e.to_string())?;
        dumps.push(DumpedDatabase {
            service: service.name.clone(),
            engine: database.engine,
            version: Reference::parse(&service.image).and_then(|image| image.tag),
            file: format!("dumps/{file}"),
            size,
        });
    }

    Ok(dumps)
}

/// Stops what runs, exports every volume, and starts the same containers again whatever happened.
/// Returns each volume with its archive's size, and a phrase for each container that did not start.
async fn archive(
    containers: &Containers,
    service: &Service,
    backup: &Backup,
    volumes: &[String],
    workdir: &Path,
    log: &mut String,
) -> Result<(Vec<(String, u64)>, Vec<String>), String> {
    let running: Vec<String> = containers
        .stack_containers(&service.app_name)
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|c| c.is_running())
        .map(|c| c.name)
        .collect();

    let since = laravel::now().timestamp();

    let exported = stop_and_export(containers, backup, &running, volumes, workdir, log).await;

    // All of them, also one whose stop failed: it may still go down later, and starting a
    // container that runs changes nothing. Also for a backup that was given up, because nobody
    // else knows what it stopped, unless an operation has had the service since...
    let mut down = Vec::new();
    for name in running.iter().rev() {
        if keep(backup).await.is_err() && !may_start_again(service.id, since).await.unwrap_or(false) {
            tracing::warn!(
                backup = backup.id,
                container = %name,
                "A backup that had been given up did not start this container again: another operation took the service"
            );
            continue;
        }
        log.push_str(&format!("▸ Start {name}\n"));
        if let Err(error) = containers.act(name, ContainerAction::Start).await {
            log.push_str(&format!("  ! {error}\n"));
            down.push(format!("{name} did not start again ({error})"));
        }
    }

    match exported {
        Ok(archived) => Ok((archived, down)),
        Err(error) => Err(and_down(error, &down)),
    }
}

/// Whether a given-up backup should still start what it stopped. A backup that followed it found
/// those containers down and leaves them so, which is why this waits until it has its archives.
/// An operation that has the service, or has had it `since`, decided for itself what runs.
async fn may_start_again(service_id: u64, since: Timestamp) -> laravel::Result<bool> {
    while is_archiving(service_id).await? {
        task::sleep(Duration::from_secs(1)).await;
    }

    Ok(Service::find(service_id).await?.is_some()
        && !deploys::is_under_way(service_id).await?
        && !deploys::ended_since(service_id, since).await?)
}

/// Whether a backup still needs the service's containers to stay down. One that uploads doesn't:
/// it has recorded its `volumes`.
async fn is_archiving(service_id: u64) -> laravel::Result<bool> {
    recover().await?;

    Backup::query()
        .filter(Backup::service_id.eq(service_id))
        .filter(Backup::status.is_in(ACTIVE))
        .filter(Backup::volumes.is_null())
        .exists()
        .await
}

async fn stop_and_export(
    containers: &Containers,
    backup: &Backup,
    running: &[String],
    volumes: &[String],
    workdir: &Path,
    log: &mut String,
) -> Result<Vec<(String, u64)>, String> {
    // Files and terminals somebody has open there would write into what is copied.
    keep(backup).await?;
    containers.remove_helpers(volumes).await.map_err(|e| e.to_string())?;
    for name in running {
        keep(backup).await?;
        log.push_str(&format!("▸ Stop {name}\n"));
        containers
            .act(name, ContainerAction::Stop)
            .await
            .map_err(|e| e.to_string())?;
    }

    let mut archived = Vec::new();
    for volume in volumes {
        keep(backup).await?;
        log.push_str(&format!("▸ Archive {volume}\n"));
        let size = containers
            .export_volume(volume, &archive_path(workdir, volume))
            .await
            .map_err(|e| e.to_string())?;
        log.push_str(&format!("  {}\n", human_size(size)));
        archived.push((volume.clone(), size));
    }

    Ok(archived)
}

/// Every destination gets its copy, one after the other, fastest-priority first. The backup
/// stands when at least one destination holds every archive. Returns a phrase for each one that
/// doesn't.
async fn upload(backup: &Backup, workdir: &Path, log: &mut String) -> Result<Vec<String>, String> {
    let copies = copies_in_order(backup.id).await.map_err(|e| e.to_string())?;
    if copies.is_empty() {
        return Err("No S3 destination is configured.".into());
    }

    let total = copies.len();
    let mut refused = Vec::new();
    for (copy, destination) in copies {
        keep(backup).await?;
        log.push_str(&format!("▸ Upload to {}\n", destination.name));
        let unfinished = BackupCopy::query()
            .filter(BackupCopy::id.eq(copy.id))
            .filter(BackupCopy::status.is_in(ACTIVE));
        update!(unfinished.clone() { status: "running" })
            .await
            .map_err(|e| e.to_string())?;

        let result = upload_to(&destination, backup, workdir).await;
        let (status, detail) = match &result {
            Ok(()) => ("succeeded", None),
            Err(error) => {
                log.push_str(&format!("  ! {error}\n"));
                refused.push(no_copy_on(&destination.name, error));
                ("failed", Some(error.clone()))
            }
        };
        update!(unfinished {
            status,
            detail,
            finished_at: laravel::now(),
        })
        .await
        .map_err(|e| e.to_string())?;
    }

    if refused.len() == total {
        return Err("No destination accepted the backup.".into());
    }

    Ok(refused)
}

async fn upload_to(destination: &S3Destination, backup: &Backup, workdir: &Path) -> Result<(), String> {
    let bucket = destination.client().map_err(|e| e.to_string())?;

    // First, so whatever a cut-off upload leaves in the storage says what it belongs to.
    if backup.identity.is_some() {
        bucket
            .upload(&backup.manifest_key(), &workdir.join(MANIFEST))
            .await
            .map_err(|e| e.to_string())?;
    }
    for volume in backup.volume_names() {
        bucket
            .upload(&backup.key(volume), &archive_path(workdir, volume))
            .await
            .map_err(|e| e.to_string())?;
    }
    for file in backup.dump_names() {
        bucket
            .upload(&backup.dump_key(file), &workdir.join("dumps").join(file))
            .await
            .map_err(|e| e.to_string())?;
    }

    Ok(())
}

async fn copies_in_order(backup_id: u64) -> laravel::Result<Vec<(BackupCopy, S3Destination)>> {
    let mut copies = Vec::new();

    for destination in S3Destination::by_priority().await? {
        let copy = BackupCopy::query()
            .filter(BackupCopy::backup_id.eq(backup_id))
            .filter(BackupCopy::s3_destination_id.eq(destination.id))
            .first()
            .await?;
        if let Some(copy) = copy {
            copies.push((copy, destination));
        }
    }

    Ok(copies)
}

/// Keeps as many of the service's newest good backups as its plan says and deletes every finished
/// one older than those, from every destination. Uploaded ones stay and don't count. Reads the
/// plan again: a backup takes hours, and somebody may have asked for more to be kept meanwhile.
pub async fn prune(service: &Service) -> laravel::Result<()> {
    let Some(service) = Service::find(service.id).await? else {
        return Ok(());
    };
    let keep = backup_plans::load(&service).await?.settings.keep.max(1) as usize;
    let good = Backup::query()
        .filter(Backup::service_id.eq(service.id))
        .filter(Backup::is_good() & Backup::was_made_here())
        .order_by(Backup::id.desc())
        .get()
        .await?;
    let Some(oldest_kept) = good.get(keep - 1) else {
        return Ok(());
    };

    let expired = Backup::query()
        .filter(Backup::service_id.eq(service.id))
        .filter(Backup::id.lt(oldest_kept.id))
        .filter(Backup::status.is_in(["succeeded", "failed"]))
        .filter(Backup::was_made_here())
        .get()
        .await?;

    for backup in expired {
        if delete_objects(&backup).await {
            backup.delete().await?;
        }
    }

    Ok(())
}

/// Deletes the backup's archives everywhere they might be. A destination that can't be reached
/// keeps the row, so the next prune tries again.
async fn delete_objects(backup: &Backup) -> bool {
    let Ok(copies) = copies_in_order(backup.id).await else {
        return false;
    };
    let mut all_gone = true;

    for (_, destination) in copies {
        let Ok(bucket) = destination.client() else {
            all_gone = false;
            continue;
        };
        let keys = backup
            .volume_names()
            .into_iter()
            .map(|v| backup.key(v))
            .chain(backup.dump_names().into_iter().map(|f| backup.dump_key(f)))
            .chain(backup.identity.is_some().then(|| backup.manifest_key()));
        for key in keys {
            if bucket.delete(&key).await.is_err() {
                all_gone = false;
            }
        }
    }

    all_gone
}

/// Restores a backup onto `server` (None = the hub's own machine) and deploys the service there.
/// Restoring onto another server moves the service; whatever still runs on the old one stays.
pub async fn restore(backup: &Backup, server: Option<&Server>, hub: Hub) -> laravel::Result<Deployment> {
    let service = Service::find_or_fail(backup.service_id).await?;
    let deployment = deploys::claim(&service, "restore", Trigger::Manual)
        .await?
        .ok_or_else(|| laravel::Error::msg(format!("{} is busy with another operation", service.name)))?;

    let (started, backup_id, server_id) = (deployment.clone(), backup.id, server.map(|s| s.id));
    task::background(Box::pin(async move {
        operations::alive(
            started.runner.clone(),
            BEAT,
            || deploys::beat(&started),
            run_restore(started.clone(), backup_id, server_id, hub),
        )
        .await
    }))?;

    Ok(deployment)
}

async fn run_restore(
    mut deployment: Deployment,
    backup_id: u64,
    server_id: Option<u64>,
    hub: Hub,
) -> laravel::Result<()> {
    let backup = Backup::find_or_fail(backup_id).await?;
    let mut service = Service::find_or_fail(backup.service_id).await?;
    if !deploys::begin(&deployment).await? {
        return Ok(());
    }

    if service.server_id != server_id {
        update!(service { server_id }).await?;
    }

    let workdir = hub.data_dir().join("restores").join(deployment.id.to_string());
    let mut log = String::new();
    let outcome = download_and_import(&service, &deployment, &backup, &hub, &workdir, &mut log).await;
    let _ = tokio::fs::remove_dir_all(&workdir).await;

    let restored = outcome.is_ok();
    let (ended, follow_up) = match outcome {
        Ok(()) => {
            // Recorded before the restore ends, so nobody finds the service free in between...
            let follow_up = deploys::record_queued(&service, deploys::Action::Deploy.name(), Trigger::Hub).await?;
            let ended = deploys::end(&mut deployment, Ok(()), log).await?;
            (ended, Some(follow_up))
        }
        Err(error) => {
            let ended = deploys::end(&mut deployment, Err(error), log).await?;
            (ended, None)
        }
    };
    if !ended {
        tracing::warn!(
            deployment = deployment.id,
            restored,
            "A restore ended after it had been given up as cut off"
        );
        if let Some(follow_up) = follow_up {
            follow_up.delete().await?;
        }
        return Ok(());
    }

    match follow_up {
        Some(follow_up) => task::background(deploys::running(follow_up.id, deploys::Action::Deploy, hub)),
        None => deploys::run_waiting(service.id, hub).await,
    }
}

async fn download_and_import(
    service: &Service,
    deployment: &Deployment,
    backup: &Backup,
    hub: &Hub,
    workdir: &Path,
    log: &mut String,
) -> Result<(), String> {
    let volumes: Vec<String> = backup.volume_names().into_iter().map(str::to_owned).collect();
    tokio::fs::create_dir_all(workdir).await.map_err(|e| e.to_string())?;

    // Everything is downloaded before anything is touched, so a dead destination leaves the
    // service as it was...
    download(backup, &volumes, workdir, log).await?;

    let containers = deploys::containers(service, hub).await.map_err(|e| e.to_string())?;
    let existing = containers
        .stack_containers(&service.app_name)
        .await
        .map_err(|e| e.to_string())?;
    deploys::keep(deployment).await?;
    // Docker refuses to replace a volume whose files somebody has open.
    containers.remove_helpers(&volumes).await.map_err(|e| e.to_string())?;
    for container in existing {
        deploys::keep(deployment).await?;
        log.push_str(&format!("▸ Remove {}\n", container.name));
        containers
            .act(&container.name, ContainerAction::Remove)
            .await
            .map_err(|e| e.to_string())?;
    }

    for volume in &volumes {
        deploys::keep(deployment).await?;
        log.push_str(&format!("▸ Restore {volume}\n"));
        containers
            .import_volume(volume, &service.app_name, &archive_path(workdir, volume))
            .await
            .map_err(|e| e.to_string())?;
    }

    log.push_str("▸ Deploying with the restored volumes\n");
    Ok(())
}

/// Takes the archives from the first destination, by priority, that holds them all.
async fn download(backup: &Backup, volumes: &[String], workdir: &Path, log: &mut String) -> Result<(), String> {
    for (copy, destination) in copies_in_order(backup.id).await.map_err(|e| e.to_string())? {
        if copy.status != "succeeded" {
            continue;
        }
        log.push_str(&format!("▸ Download from {}\n", destination.name));

        match download_from(&destination, backup, volumes, workdir).await {
            Ok(size) => {
                log.push_str(&format!("  {}\n", human_size(size)));
                return Ok(());
            }
            Err(error) => log.push_str(&format!("  ! {error}\n")),
        }
    }

    Err("No destination could provide this backup.".into())
}

async fn download_from(
    destination: &S3Destination,
    backup: &Backup,
    volumes: &[String],
    workdir: &Path,
) -> Result<u64, String> {
    let bucket = destination.client().map_err(|e| e.to_string())?;
    let mut total = 0;

    for volume in volumes {
        total += bucket
            .download(&backup.key(volume), &archive_path(workdir, volume))
            .await
            .map_err(|e| e.to_string())?;
    }

    Ok(total)
}

/// Restores the newest good backup of every service on `server`, for a machine that was
/// replaced: the server row keeps its WireGuard address and only its real address changed.
pub async fn restore_server(server: &Server, hub: &Hub) -> laravel::Result<usize> {
    let services = Service::query().filter(Service::server_id.eq(server.id)).get().await?;
    let mut started = 0;

    for service in services {
        let Some(backup) = Backup::latest_restorable(service.id).await? else {
            continue;
        };
        rollout_recovery::abandon(
            &service,
            "Given up: its machine was replaced and restored from backups.",
        )
        .await?;
        if !busy(&service).await? {
            restore(&backup, Some(server), hub.clone()).await?;
            started += 1;
        }
    }

    for mut database in Database::query()
        .filter(Database::server_id.eq(server.id))
        .get()
        .await?
    {
        if !database.is_managed() || database_backups::busy(&database).await? {
            continue;
        }
        if let Some(backup) = DatabaseBackup::latest_restorable(database.id).await?
            && database_backups::restore(&mut database, &backup, hub.clone()).await?
        {
            started += 1;
        }
    }

    Ok(started)
}

fn archive_path(workdir: &Path, volume: &str) -> PathBuf {
    workdir.join(format!("{volume}.tar.gz"))
}

pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }

    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}
