//! Backups of a service's volumes. `restores` puts them back.
//!
//! A backup stops the service's running containers, exports each volume it owns into a gzipped
//! archive on the hub's disk, starts the containers again, and only then uploads the archives
//! to every S3 destination in priority order. The service is down for the copy, never for a
//! slow upload. Databases adopted from the service's Compose file are also dumped first, while
//! they still run, so a backup holds an engine-level copy next to the raw volume. Background
//! work like deploys: a backup cut short by a restart is simply retried by the next scheduled run.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use hub_ops::compose::StackService;
use hub_ops::{Action as ContainerAction, Containers, Engine, FileError, Standstill};
use laravel::db::{Builder, Json};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::task;
use laravel::time::tz::TimeZone;
use laravel::time::{Timestamp, ToSpan, ZonedDateTime};

use crate::config::hub::Hub;
use crate::events::OperationKind;
use crate::models::{Backup, BackupCopy, Database, Deployment, Project, S3Destination, Service};
use crate::support::backup_identity::{DumpedDatabase, Identity, Running};
use crate::support::backup_plans::{self, plan_of};
use crate::support::databases;
use crate::support::deploys::{self, tail};
use crate::support::nightly;
use crate::support::operations::{self, BEAT};
use crate::support::registry::Reference;
use crate::support::restores;
use crate::support::s3_checks;

/// Not finished: about to start, or under way.
const ACTIVE: [&str; 2] = ["queued", "running"];

/// The backup's `Identity`, in the folder it is made in.
const MANIFEST: &str = "manifest.json";

const UPLOAD_CUT_OFF: &str =
    "The hub restarted before this upload was stored. It keeps the file for a day: try again in the list of backups.";

const CUT_OFF: &str = "The hub restarted before this backup finished. Containers it had stopped may still be down: \
                       deploy the service to start them.";

pub async fn has_destinations() -> laravel::Result<bool> {
    S3Destination::query().exists().await
}

/// Whether the service is being backed up, or anything else is going on with it.
pub async fn busy(service: &Service) -> laravel::Result<bool> {
    deploys::busy(service).await
}

/// Whether a backup of the service is under way. One that somebody uploaded doesn't count: it only
/// goes to the storage.
pub async fn running(service: &Service) -> laravel::Result<bool> {
    recover().await?;

    is_under_way(service.id).await
}

/// Whether a backup has the service's containers right now, or is about to.
pub(crate) async fn is_under_way(service_id: u64) -> laravel::Result<bool> {
    Backup::query()
        .filter(Backup::service_id.eq(service_id))
        .filter(Backup::status.is_in(ACTIVE))
        .filter(Backup::was_made_here())
        .exists()
        .await
}

/// Whether a backup somebody uploaded is on its way to the storage.
pub async fn is_storing_upload(service: &Service) -> laravel::Result<bool> {
    Backup::query()
        .filter(Backup::service_id.eq(service.id))
        .filter(Backup::status.is_in(ACTIVE))
        .filter(!Backup::was_made_here())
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

    let reason = if backup.is_upload() { UPLOAD_CUT_OFF } else { CUT_OFF };

    finish(as_seen, &mut backup, Err(reason.into()), log).await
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
                // One that was given up was not refused.
                operations::still_owned(owned).await?;
                s3_checks::check_after_refusal(&destination).await;
            }
        }
    }

    operations::still_owned(owned).await?;
    if stored.on.is_empty() {
        return Err("No destination accepted the backup.".into());
    }
    Ok(stored)
}

const NO_COPY: &str = " has no copy (";

fn no_copy_on(destination: &str, error: &str) -> String {
    format!("{destination}{NO_COPY}{error})")
}

/// Whether a line of a backup's `missed` is about this destination.
pub(crate) fn is_no_copy_on(destination: &str, missed: &str) -> bool {
    missed
        .strip_prefix(destination)
        .is_some_and(|rest| rest.starts_with(NO_COPY))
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

    plan_copies(&backup).await?;

    Ok(backup)
}

async fn plan_copies(backup: &Backup) -> laravel::Result<()> {
    for destination in S3Destination::by_priority().await? {
        create!(BackupCopy {
            backup: backup,
            s3_destination: &destination,
            status: "queued",
        })
        .await?;
    }

    Ok(())
}

/// Records a backup if nothing else is going on with the service. The web server and the
/// scheduler agree on one like `deploys::claim`: each looks again once its own row is there, and
/// the older one stays. The nightly run lists its services hours before the last one's turn, so
/// it skips one that was switched off since or no longer runs: a restore that failed halfway
/// leaves contents that must not push out a good backup.
pub async fn claim(service: &Service, trigger: &str) -> laravel::Result<Option<Backup>> {
    let _handover = deploys::HANDOVER.lock().await;
    if deploys::is_in_hand(service.id).await? || busy(service).await? {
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
        .filter(Backup::was_made_here())
        .filter(Backup::id.lt(backup.id))
        .exists()
        .await?;
    if overtaken || deploys::is_in_hand(service.id).await? {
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
        let kind = match backup.is_upload() {
            true => OperationKind::BackupUpload,
            false => OperationKind::Backup,
        };
        operations::announce(kind, Some(service.uuid), &service.name, &outcome).await;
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
    let export = prepare_export(&containers, service, &volumes, hub, log).await?;

    tokio::fs::create_dir_all(workdir.join("dumps"))
        .await
        .map_err(|e| e.to_string())?;
    let dumps = dump_databases(&running, service, hub, workdir, log).await?;
    let (archived, mut left) = archive(&containers, service, backup, &export, workdir, log).await?;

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

        let files = made_in(backup, workdir).await.map_err(|e| e.to_string())?;
        upload(backup, &files, log).await
    }
    .await;
    left.extend(uploaded.map_err(|error| and_down(error, &left))?);

    Ok(left)
}

/// Where the bytes of one of a backup's files are on this machine: a file of its own, or a part of
/// the tar somebody uploaded.
#[derive(Debug, Clone)]
pub struct Local {
    pub path: PathBuf,
    pub offset: u64,
    pub size: u64,
}

/// A backup's files by their key in the storage.
pub type Files = Vec<(String, Local)>;

/// The files of a backup made in `workdir`, the manifest first, so whatever a cut-off upload leaves in
/// the storage says what it belongs to.
async fn made_in(backup: &Backup, workdir: &Path) -> std::io::Result<Files> {
    let volumes = backup
        .volume_names()
        .into_iter()
        .map(|volume| (backup.key(volume), archive_path(workdir, volume)));
    let dumps = backup
        .dump_names()
        .into_iter()
        .map(|file| (backup.dump_key(file), workdir.join("dumps").join(file)));

    let manifest = (backup.manifest_key(), workdir.join(MANIFEST));

    let mut files = Files::new();
    for (key, path) in std::iter::once(manifest).chain(volumes).chain(dumps) {
        let size = tokio::fs::metadata(&path).await?.len();
        files.push((key, Local { path, offset: 0, size }));
    }

    Ok(files)
}

/// The volumes to copy, and how.
struct Export<'a> {
    volumes: &'a [String],
    /// A restore may have left files in them. `tar` in a helper leaves those out, and
    /// a Podman server's own export doesn't.
    has_leftovers: bool,
}

/// Gets what the export runs on onto the machine, before anything is stopped for it: a registry can
/// take its time, or refuse.
async fn prepare_export<'a>(
    containers: &Containers,
    service: &Service,
    volumes: &'a [String],
    hub: &Hub,
    log: &mut String,
) -> Result<Export<'a>, String> {
    let mut has_leftovers = restores::left_something(service.id).await.map_err(|e| e.to_string())?;
    if containers.exports_volumes() && !has_leftovers {
        has_leftovers = hold_leftovers(containers, volumes, log).await;
    }
    let mut export = Export { volumes, has_leftovers };
    if containers.exports_volumes() && !export.has_leftovers {
        return Ok(export);
    }

    if let Err(error) = containers.ensure_helper(&hub.containers()).await {
        if !containers.exports_volumes() {
            let machine = restores::machine_name(service.server_id)
                .await
                .map_err(|e| e.to_string())?;
            return Err(format!("{machine} has no helper image to copy volumes with: {error}"));
        }
        log.push_str(&format!(
            "! The archives may hold files an earlier restore left: the machine has no helper image to leave them out with. {error}\n"
        ));
        export.has_leftovers = false;
    }

    Ok(export)
}

/// Looks into the volumes for what a restore left. Every restore needs the helper image, so a machine
/// without it has seen none, or its last one failed and `left_something` knows.
async fn hold_leftovers(containers: &Containers, volumes: &[String], log: &mut String) -> bool {
    for volume in volumes {
        match containers.holds_leftovers(volume).await {
            Ok(false) => {}
            Ok(true) => return true,
            Err(FileError::NoHelper) => return false,
            Err(error) => log.push_str(&format!(
                "! The archive of {volume} may hold files an earlier restore left: it could not be looked at. {error}\n"
            )),
        }
    }

    false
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
/// to the `saved` file has no container yet, and one that has left it has none any more.
async fn dump_databases(
    running: &Running,
    saved: &Service,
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
    let links = databases::links(saved).await.map_err(|e| e.to_string())?;
    let saved = links.stack(saved).ok();

    for mut database in databases {
        let stack = &running.stack;
        // What the container runs, not what the saved file made of it since...
        let Some((service, engine)) = stack
            .services
            .iter()
            .find(|service| stack.container_name(&service.name) == database.container)
            .and_then(|service| Some((service, Engine::detect(&service.image)?)))
        else {
            let is_its = |service: &StackService| stack.container_name(&service.name) == database.container;
            if saved.as_ref().is_none_or(|saved| saved.services.iter().any(is_its)) {
                log.push_str(&format!(
                    "▸ {} is not deployed, so there is nothing to dump\n",
                    database.name
                ));
            }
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

/// Stops what runs or would start again by itself, exports every volume, and starts the same
/// containers again whatever happened.
/// Returns each volume with its archive's size, and a phrase for each container that did not start.
async fn archive(
    containers: &Containers,
    service: &Service,
    backup: &Backup,
    export: &Export<'_>,
    workdir: &Path,
    log: &mut String,
) -> Result<(Vec<(String, u64)>, Vec<String>), String> {
    let mut stopped = Vec::new();
    let since = laravel::now().timestamp();
    let exported = stop_and_export(containers, service, backup, &mut stopped, export, workdir, log).await;

    // All of them, also one whose stop failed: it may still go down later, and starting a
    // container that runs changes nothing. Also for a backup that was given up, because nobody
    // else knows what it stopped, unless an operation has had the service since...
    let mut down = Vec::new();
    for name in stopped.iter().rev() {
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
        .filter(Backup::was_made_here())
        .filter(Backup::volumes.is_null())
        .exists()
        .await
}

async fn stop_and_export(
    containers: &Containers,
    service: &Service,
    backup: &Backup,
    stopped: &mut Vec<String>,
    export: &Export<'_>,
    workdir: &Path,
    log: &mut String,
) -> Result<Vec<(String, u64)>, String> {
    let volumes = export.volumes;
    // Files and terminals somebody has open there would write into what is copied.
    keep(backup).await?;
    containers.remove_helpers(volumes).await.map_err(|e| e.to_string())?;
    if export.has_leftovers {
        for volume in volumes {
            if let Err(error) = containers.unstage(volume).await {
                log.push_str(&format!(
                    "! What an earlier restore left in {volume} was not removed: {error}\n"
                ));
            }
        }
    }
    let mut standstill = Standstill::of(containers, &service.app_name);
    loop {
        let moving = standstill.moving().await?;
        if moving.is_empty() {
            break;
        }
        for name in moving {
            keep(backup).await?;
            log.push_str(&format!("▸ Stop {name}\n"));
            if !stopped.contains(&name) {
                stopped.push(name.clone());
            }
            containers
                .act(&name, ContainerAction::Stop)
                .await
                .map_err(|e| e.to_string())?;
        }
    }

    let mut archived = Vec::new();
    for volume in volumes {
        keep(backup).await?;
        log.push_str(&format!("▸ Archive {volume}\n"));
        let path = archive_path(workdir, volume);
        let size = match export.has_leftovers {
            true => containers.export_with_tar(volume, &path).await,
            false => containers.export_volume(volume, &path).await,
        }
        .map_err(|e| e.to_string())?;
        log.push_str(&format!("  {}\n", human_size(size)));
        archived.push((volume.clone(), size));
    }

    Ok(archived)
}

/// Every destination gets its copy, one after the other, fastest-priority first. The backup
/// stands when at least one destination holds every archive. Returns a phrase for each one that
/// doesn't.
async fn upload(backup: &Backup, files: &Files, log: &mut String) -> Result<Vec<String>, String> {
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

        let result = upload_to(backup, &destination, files).await;
        if Backup::find(backup.id).await.map_err(|e| e.to_string())?.is_none() {
            // Whoever removed the service deletes what each storage had by then, which leaves this one.
            take_back(&destination, files).await;
            return Err("The service was removed meanwhile.".into());
        }
        keep(backup).await?;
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
        if result.is_err() {
            s3_checks::check_after_refusal(&destination).await;
        }
    }

    if refused.len() == total {
        return Err("No destination accepted the backup.".into());
    }

    Ok(refused)
}

/// Deletes files no row knows any more.
async fn take_back(destination: &S3Destination, files: &Files) {
    for (key, _) in files {
        let deleted = match destination.client() {
            Ok(bucket) => bucket.delete(key).await,
            Err(error) => Err(error),
        };
        if let Err(error) = deleted {
            tracing::warn!(destination = %destination.name, key, %error, "A file of a removed service stays in the storage");
        }
    }
}

async fn upload_to(backup: &Backup, destination: &S3Destination, files: &Files) -> Result<(), String> {
    let bucket = destination.client().map_err(|e| e.to_string())?;

    for (key, file) in files {
        keep(backup).await?;
        bucket
            .upload_part_of(key, &file.path, file.offset, file.size)
            .await
            .map_err(|e| e.to_string())?;
    }

    Ok(())
}

/// The engine's name for a volume the Compose file calls `name`.
pub(crate) fn volume_of(app_name: &str, name: &str) -> String {
    format!("{app_name}_{name}")
}

/// Records a backup somebody uploaded, for `store_uploaded` to go on with.
pub(crate) async fn record_uploaded(service: &Service, identity: Identity) -> laravel::Result<Backup> {
    let mut backup = create(service, "upload").await?;
    let names = |names: Vec<String>| Some(names.join("\n")).filter(|names| !names.is_empty());
    let volumes = identity
        .volumes
        .iter()
        .map(|volume| volume_of(&service.app_name, &volume.name))
        .collect();
    let dumps = identity
        .databases
        .iter()
        .map(|dump| dump.file.trim_start_matches("dumps/").to_owned())
        .collect();
    let sizes = identity.volumes.iter().map(|volume| volume.size);
    let size: u64 = sizes.chain(identity.databases.iter().map(|dump| dump.size)).sum();
    update!(backup {
        status: "running",
        volumes: names(volumes),
        dumps: names(dumps),
        size_bytes: size as i64,
        identity: Some(Json(identity)),
    })
    .await?;

    Ok(backup)
}

/// Takes up an uploaded backup that failed once more, for every destination there is now. `None` when
/// somebody else did.
pub(crate) async fn claim_uploaded(backup: &Backup) -> laravel::Result<Option<Backup>> {
    let failed = Backup::query()
        .filter(Backup::id.eq(backup.id))
        .filter(!Backup::was_made_here())
        .filter(Backup::status.eq("failed"));
    let claimed = update!(failed {
        status: "running",
        runner: Some(operations::runner()),
        heartbeat_at: laravel::now(),
        finished_at: None::<Timestamp>,
        log: None::<String>,
    })
    .await?;
    if claimed == 0 {
        return Ok(None);
    }

    BackupCopy::query()
        .filter(BackupCopy::backup_id.eq(backup.id))
        .delete()
        .await?;
    let backup = Backup::find_or_fail(backup.id).await?;
    plan_copies(&backup).await?;

    Ok(Some(backup))
}

/// Copies an uploaded backup to the storages without waiting for that. Its files lie in `folder`,
/// which stays when no storage takes them, so they needn't be uploaded again.
pub(crate) fn store_uploaded(mut backup: Backup, files: Files, folder: PathBuf) -> laravel::Result<()> {
    let (row, runner) = (owned(&backup), backup.runner.clone());
    let work = async move {
        let mut log = String::new();
        let outcome = upload(&backup, &files, &mut log)
            .await
            .map_err(|error| format!("{error} The hub keeps the file for a day: try again in the list of backups."));
        if outcome.is_ok() || Backup::find(backup.id).await?.is_none() {
            let _ = tokio::fs::remove_dir_all(&folder).await;
        }
        if !finish(owned(&backup), &mut backup, outcome, log).await? {
            tracing::warn!(
                backup = backup.id,
                "An upload ended after it had been given up as cut off"
            );
        }
        Ok(())
    };

    task::background(Box::pin(async move {
        operations::alive(runner, BEAT, || beat(&row), work).await
    }))
}

/// The backups this process is deleting, by UUID: numeric ids repeat between the databases of tests.
static DELETING: LazyLock<Mutex<HashSet<Uuid>>> = LazyLock::new(Mutex::default);

fn deleting() -> MutexGuard<'static, HashSet<Uuid>> {
    DELETING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Keeps a backup in `DELETING` until dropped, also when its work panics.
struct Deleting(Uuid);

impl Deleting {
    fn new(id: Uuid) -> Option<Self> {
        // Not `then_some`: dropping the one it made in vain would wait for this very lock.
        deleting().insert(id).then(|| Self(id))
    }
}

impl Drop for Deleting {
    fn drop(&mut self) {
        deleting().remove(&self.0);
    }
}

/// Whether somebody deletes the backup right now, or has. A restore asks once its own row is there,
/// and `delete` looks for that row once it stands in `DELETING`, so one of them always sees the other.
pub(crate) async fn is_going(backup: &Backup) -> laravel::Result<bool> {
    Ok(deleting().contains(&backup.uuid) || Backup::find(backup.id).await?.is_none())
}

async fn is_restoring(service_id: u64) -> laravel::Result<bool> {
    Deployment::query()
        .filter(Deployment::service_id.eq(service_id))
        .filter(Deployment::action.eq("restore"))
        .filter(Deployment::is_unfinished())
        .exists()
        .await
}

/// Deletes a backup and its files. The error says why it stays on the list.
pub async fn delete(backup: &Backup) -> laravel::Result<Result<(), String>> {
    if backup.is_active() {
        return Ok(Err("It is still being made. Delete it when it has ended.".into()));
    }
    let Some(_deleting) = Deleting::new(backup.uuid) else {
        return Ok(Err("It is being deleted already.".into()));
    };
    if is_restoring(backup.service_id).await? {
        return Ok(Err(
            "The service is being restored. Try again when that has ended.".into()
        ));
    }

    let refusals = delete_objects(backup).await?;
    if !refusals.is_empty() {
        return Ok(Err(format!("It stays on the list: {}.", refusals.join("; "))));
    }
    backup.clone().delete().await?;

    Ok(Ok(()))
}

pub(crate) async fn copies_in_order(backup_id: u64) -> laravel::Result<Vec<(BackupCopy, S3Destination)>> {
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
        let Some(_deleting) = Deleting::new(backup.uuid) else {
            continue;
        };
        // Maybe from this one. The next good backup deletes it then.
        if is_restoring(service.id).await? {
            break;
        }
        if delete_objects(&backup).await?.is_empty() {
            backup.delete().await?;
        }
    }

    Ok(())
}

/// Deletes the backup's files everywhere they might be. A destination that can't be reached keeps its
/// copy and the row, so the next try goes on from there. Answers with a phrase for each of those.
async fn delete_objects(backup: &Backup) -> laravel::Result<Vec<String>> {
    let keys = backup.keys();
    let mut refusals = Vec::new();

    for (copy, destination) in copies_in_order(backup.id).await? {
        let deleted = async {
            let bucket = destination.client().map_err(|e| e.to_string())?;
            for key in &keys {
                bucket.delete(key).await.map_err(|e| e.to_string())?;
            }
            Ok::<_, String>(())
        }
        .await;
        match deleted {
            Ok(()) => copy.delete().await?,
            Err(error) => refusals.push(format!("{} still has a copy ({error})", destination.name)),
        }
    }

    Ok(refusals)
}

pub(crate) fn archive_path(workdir: &Path, volume: &str) -> PathBuf {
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
