//! What the hub deletes by itself at night, by the settings in `maintenance`, and the deletion of
//! images somebody ticked. Everything is named one by one and never forced; an engine's `prune` is
//! never called, and a volume with somebody's data is never part of a command.
//!
//! Deploys run in the web server and this in the scheduler, and neither can hold the other off. So
//! whether a machine is busy is asked again before every deletion, and what is younger than a day
//! stays: a deploy that begins right after the question makes its containers and its copy of the
//! repository afresh.

mod folders;

use std::collections::BTreeMap;
use std::time::Duration;

use hub_ops::labels::{HELPER_LABEL, SOURCE_LABEL};
use hub_ops::{ContainerDetails, Containers, Image, ImageRemoval};
use laravel::cache;
use laravel::db::Json;
use laravel::model::update;
use laravel::task;
use laravel::time::{Span, Timestamp, ToSpan};
use serde::Serialize;

use crate::config::hub::Hub;
use crate::models::{Deployment, Maintenance, Service};
use crate::support::machines::{self, Machine};
use crate::support::{deploys, nightly, rollbacks, rollouts};

/// What is younger may belong to work the hub knows nothing of yet.
const SETTLED_HOURS: i64 = 24;
/// Longer than any command a helper container runs.
const HELPER_HOURS: i64 = 12;
/// How long before the end of its hours the cleanup stops waiting for a busy machine.
const LAST_CALL_HOURS: i64 = 1;
/// Notes the page can show for one machine.
const MOST_NOTES: usize = 20;

/// Says that a cleanup runs. It is written again every minute, so it outlives a hub that was cut
/// off only for a while.
const RUNNING: &str = "cleanup:running";
const RUNNING_MINUTES: i64 = 5;
const BEAT: Duration = Duration::from_secs(60);

const BUSY: &str = "Skipped: a deploy, restore or removal was running.";
const BUSY_NOW: &str = "Stopped there: a deploy, restore or removal started.";

/// The images that were deleted from a machine, and why others were not.
#[derive(Debug, Default)]
pub struct Removal {
    pub deleted: usize,
    /// Layers that other images share stay on the disk, so it may be less.
    pub freed: u64,
    /// A sentence for each image the hub keeps on purpose.
    pub kept: Vec<String>,
    /// The same for what the engine refused.
    pub refused: Vec<String>,
    /// Something began on the machine, so the rest was left alone.
    pub stopped: bool,
}

/// What a cleanup did, as `maintenance.cleanup_report` has it.
#[derive(Debug, Default, Serialize)]
pub struct Report {
    pub machines: Vec<MachineReport>,
    /// Folders and files of the hub's own data directory.
    pub folders: usize,
}

#[derive(Debug, Default, Serialize)]
pub struct MachineReport {
    pub name: String,
    pub images: usize,
    pub freed: u64,
    pub volumes: usize,
    pub containers: usize,
    pub notes: Vec<String>,
}

impl MachineReport {
    fn note(&mut self, note: impl Into<String>) {
        let note = note.into();
        if self.notes.len() < MOST_NOTES && !self.notes.contains(&note) {
            self.notes.push(note);
        }
    }

    fn count(&mut self, removal: Removal) {
        self.images += removal.deleted;
        self.freed += removal.freed;
        for refused in removal.refused {
            self.note(refused);
        }
        if removal.stopped {
            self.note(BUSY_NOW);
        }
    }
}

/// Whether a moment an engine wrote is longer ago. One the hub can't read is not.
fn is_older(created: Option<&str>, than: Span) -> bool {
    created
        .and_then(|created| created.parse::<Timestamp>().ok())
        .is_some_and(|created| created < laravel::now().timestamp() - than)
}

/// Deletes these images one by one and never by force. What may go is worked out again before
/// each, because whoever named them may have looked hours ago.
pub async fn remove_images(machine: &Machine, wanted: &[String]) -> laravel::Result<Result<Removal, String>> {
    let found = machines::answer(async { task::try_join!(machine.engine.images(), machine.engine.details()) });
    let (images, containers) = match found.await {
        Ok(found) => found,
        Err(error) => return Ok(Err(error)),
    };

    remove_among(machine, &images, &containers, wanted).await.map(Ok)
}

async fn remove_among(
    machine: &Machine,
    images: &[Image],
    containers: &[ContainerDetails],
    wanted: &[String],
) -> laravel::Result<Removal> {
    let server_id = machine.server_id().await?;
    let mut removal = Removal::default();
    for id in wanted {
        // Gone already is what was asked for...
        let Some(image) = images.iter().find(|image| image.id == *id) else {
            continue;
        };
        let name = image.tags.first().map_or(&id[..id.len().min(12)], String::as_str);
        // A deploy that started since may have just built this one...
        if machine.is_busy().await? {
            removal.stopped = true;
            break;
        }
        // ...and one that ended since may have made it what a rollback needs.
        let for_rollbacks = rollbacks::kept_images(server_id).await?;
        let reason = image
            .kept_because(containers, machine.is_hub())
            .or_else(|| rollbacks::kept_because(&for_rollbacks, id));
        if let Some(reason) = reason {
            removal.kept.push(format!("{name}: {reason}"));
            continue;
        }

        match machine.engine.remove_image(id).await {
            Ok(ImageRemoval::Removed) => {
                removal.deleted += 1;
                removal.freed += image.size;
                rollbacks::forget_image(server_id, id).await?;
            }
            Ok(ImageRemoval::Missing) => {}
            Ok(ImageRemoval::Kept(reason)) => removal.refused.push(format!("{name}: {reason}")),
            Err(error) => {
                removal.refused.push(format!("{name}: {error}"));
                break;
            }
        }
    }

    Ok(removal)
}

pub async fn is_running() -> bool {
    cache::has(RUNNING).await.unwrap_or(false)
}

async fn still_running() {
    if let Err(error) = cache::put(RUNNING, true, RUNNING_MINUTES.minutes()).await {
        tracing::warn!(%error, "A second cleanup could start beside this one");
    }
}

/// Cleans up when its hour has come. For the scheduler, every quarter of an hour: it is done once
/// a night, and waits for a machine where something runs as long as the night allows.
pub async fn run_due(hub: &Hub) -> laravel::Result<()> {
    let maintenance = Maintenance::current().await?;
    let now = laravel::now();
    let window = nightly::window(maintenance.cleanup_hour, &now, &hub.timezone());
    let Some(night) = window.filter(|night| night.contains(&now.timestamp())) else {
        return Ok(());
    };
    if !maintenance.cleanup_enabled || maintenance.cleaned_at.is_some_and(|at| at >= night.start) {
        return Ok(());
    }
    if now.timestamp() < night.end - LAST_CALL_HOURS.hours() {
        for machine in Machine::all(hub).await? {
            if machine.is_busy().await? {
                return Ok(());
            }
        }
    }

    run(hub).await.map(drop)
}

/// Cleans up now, by the settings. Answers false when another cleanup runs.
pub async fn run(hub: &Hub) -> laravel::Result<bool> {
    if !cache::add(RUNNING, true, RUNNING_MINUTES.minutes()).await? {
        return Ok(false);
    }
    let beat = async {
        loop {
            task::sleep(BEAT).await;
            still_running().await;
        }
    };
    let outcome = tokio::select! {
        outcome = Box::pin(clean(hub)) => outcome,
        () = beat => unreachable!("it goes on for as long as the cleanup does"),
    };
    cache::forget(RUNNING).await?;

    outcome.map(|()| true)
}

async fn clean(hub: &Hub) -> laravel::Result<()> {
    let mut maintenance = Maintenance::current().await?;
    // First, so that a cleanup that dies isn't started over all night. What the one before it did
    // must not pass for its own.
    update!(maintenance {
        cleaned_at: Some(laravel::now().timestamp()),
        cleanup_report: None::<Json<serde_json::Value>>,
    })
    .await?;

    let mut report = Report::default();
    for machine in Machine::all(hub).await? {
        let mut done = MachineReport {
            name: machine.name.clone(),
            ..MachineReport::default()
        };
        // One machine keeps nobody else from it.
        if let Err(error) = Box::pin(on_machine(hub, &machine, &maintenance, &mut done)).await {
            tracing::error!(machine = machine.name, %error, "A machine was not cleaned up");
            done.note("The hub could not finish here. Its log says why.");
        }
        report.machines.push(done);
    }
    if maintenance.cleanup_leftovers {
        report.folders = folders::remove_old(hub).await?;
    }

    update!(maintenance {
        cleanup_report: Some(Json(serde_json::to_value(&report)?))
    })
    .await?;

    Ok(())
}

async fn on_machine(
    hub: &Hub,
    machine: &Machine,
    settings: &Maintenance,
    report: &mut MachineReport,
) -> laravel::Result<()> {
    if machine.is_busy().await? {
        report.note(BUSY);
        return Ok(());
    }
    let found = machines::answer(async { task::try_join!(machine.engine.images(), machine.engine.details()) });
    let (images, containers) = match found.await {
        Ok(found) => found,
        Err(error) => {
            report.note(format!("Skipped: {error}"));
            return Ok(());
        }
    };
    let services = Service::query()
        .filter(Service::server_id.eq(machine.server_id().await?))
        .order_by(Service::id.asc())
        .get()
        .await?;

    if settings.cleanup_leftovers {
        for service in &services {
            left_by_deploys(hub, machine, service, report).await?;
            left_by_a_build(machine, service, report).await?;
        }
        helpers(machine, &containers, report).await?;
    }

    // The containers above are gone by now, so they don't hold on to an image.
    let details = match machines::answer(machine.engine.details()).await {
        Ok(details) => details,
        Err(error) => {
            report.note(error);
            return Ok(());
        }
    };
    for service in &services {
        let older: Vec<String> = rollbacks::on_record(service).await?.into_iter().collect();
        note_missing(machine, service, &images, &older).await?;
        report.count(remove_among(machine, &images, &details, &older).await?);
        if !deploys::unfinished(service).await? {
            rollbacks::trim(service).await?;
        }
    }

    if settings.cleanup_untagged {
        let old = settings.cleanup_untagged_days.max(1).saturating_mul(24).hours();
        let untagged: Vec<String> = images
            .iter()
            .filter(|image| image.tags.is_empty() && is_older(image.created.as_deref(), old))
            .map(|image| image.id.clone())
            .collect();
        report.count(remove_among(machine, &images, &details, &untagged).await?);
    }

    Ok(())
}

/// Forgets images that somebody else took off the machine, so nothing offers to return to them.
async fn note_missing(
    machine: &Machine,
    service: &Service,
    images: &[Image],
    on_record: &[String],
) -> laravel::Result<()> {
    let unlisted: Vec<String> = on_record
        .iter()
        .filter(|id| images.iter().all(|image| image.id != **id))
        .cloned()
        .collect();
    if unlisted.is_empty() {
        return Ok(());
    }
    if let Ok(missing) = machines::answer(machine.engine.missing_images(&unlisted)).await {
        for id in missing {
            rollbacks::forget_image(service.server_id, &id).await?;
        }
    }

    Ok(())
}

/// Whether nothing goes on with the service, and no deploy has yet to be finished or undone.
async fn is_quiet(service: &Service) -> laravel::Result<bool> {
    let holds = Deployment::query()
        .filter(Deployment::service_id.eq(service.id))
        .filter(Deployment::held.is_not_null())
        .exists()
        .await?;

    Ok(!holds && !deploys::busy(service).await?)
}

/// Containers of deploys that ended without them. The one in service is given its name instead.
async fn left_by_deploys(
    hub: &Hub,
    machine: &Machine,
    service: &Service,
    report: &mut MachineReport,
) -> laravel::Result<()> {
    if !is_quiet(service).await? {
        return Ok(());
    }
    let engine = deploys::containers(service, hub).await?;
    let found = machines::answer(async {
        task::try_join!(
            engine.stack_standing(&service.app_name),
            engine.stack_details(&service.app_name)
        )
    });
    let (standing, details) = match found.await {
        Ok(found) => found,
        Err(error) => {
            report.note(format!("{}: {error}", service.name));
            return Ok(());
        }
    };
    let current = rollbacks::current(service).await?;
    let left = rollouts::leftovers(&standing, current.as_ref());
    if left.is_empty() {
        return Ok(());
    }

    let ids: BTreeMap<&str, &str> = standing
        .iter()
        .map(|container| (container.name.as_str(), container.id.as_str()))
        .collect();
    let is_old = |id: &str| {
        details
            .iter()
            .find(|container| container.id == id)
            .is_some_and(|container| is_older(container.created.as_deref(), SETTLED_HOURS.hours()))
    };
    // A deploy that began meanwhile looks after them itself, and a new container of its own may
    // have a name of these by then: so by ID.
    for (id, name) in left.rename.iter().filter(|(id, _)| is_old(id)) {
        if !is_quiet(service).await? {
            return Ok(());
        }
        if let Err(error) = engine.take_over(name, id).await {
            report.note(format!("{name} was not given its name: {error}"));
        }
    }
    let removed = left
        .remove
        .iter()
        .filter_map(|name| Some((name, *ids.get(name.as_str())?)));
    for (name, id) in removed.filter(|(_, id)| is_old(id)) {
        if !is_quiet(service).await? {
            return Ok(());
        }
        discard(&machine.engine, name, id, report).await;
    }

    Ok(())
}

async fn discard(engine: &Containers, name: &str, id: &str, report: &mut MachineReport) {
    match engine.discard(id).await {
        Ok(()) => report.containers += 1,
        Err(error) => report.note(format!("{name}: {error}")),
    }
}

/// The copy of a repository that a cut-off build left in a volume of the hub's own making.
async fn left_by_a_build(machine: &Machine, service: &Service, report: &mut MachineReport) -> laravel::Result<()> {
    let name = format!("{}-source", service.app_name);
    let volume = match machines::answer(machine.engine.volume(&name)).await {
        Ok(Some(volume)) => volume,
        Ok(None) => return Ok(()),
        Err(error) => {
            report.note(format!("{name}: {error}"));
            return Ok(());
        }
    };
    let is_a_copy = volume.labels.contains_key(SOURCE_LABEL);
    if !is_a_copy || !is_older(volume.created.as_deref(), SETTLED_HOURS.hours()) || !is_quiet(service).await? {
        return Ok(());
    }
    match machine.engine.remove_volume(&name).await {
        Ok(()) => report.volumes += 1,
        Err(error) => report.note(format!("{name}: {error}")),
    }

    Ok(())
}

/// Helper containers that outlived what they were started for.
async fn helpers(
    machine: &Machine,
    containers: &[ContainerDetails],
    report: &mut MachineReport,
) -> laravel::Result<()> {
    let old = containers
        .iter()
        .filter(|container| container.labels.contains_key(HELPER_LABEL))
        .filter(|container| is_older(container.created.as_deref(), HELPER_HOURS.hours()));
    for helper in old {
        if machine.is_busy().await? {
            report.note(BUSY_NOW);
            break;
        }
        discard(&machine.engine, &helper.name, &helper.id, report).await;
    }

    Ok(())
}
