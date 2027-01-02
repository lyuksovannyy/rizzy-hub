//! Deploys, stops and removals of a service. Each one is a `Deployment` row whose log grows
//! step by step while the work runs in the background, so the page can follow it.
//!
//! Background work, not a queued job: the hub runs no queue worker. What a hub restart cuts short is
//! marked failed the next time anyone looks. Two things go on instead: a deploy that made containers
//! by then (`rollout_recovery` finishes or undoes it), and one that still waited (`resume_waiting`).
//!
//! What a deploy does with the containers, and how it is undone, is in `rollouts`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use hub_ops::archive;
use hub_ops::compose::{self, Step};
use hub_ops::{Containers, Stack};
use laravel::cache;
use laravel::db::{self, Builder, Json};
use laravel::model::{create, update};
use laravel::task;
use laravel::time::{Timestamp, ToSpan};

use crate::config::hub::Hub;
use crate::events::OperationKind;
use crate::models::{Deployment, ImageChange, Server, Service};
use crate::support::backup_identity::{Repository, Running};
use crate::support::git::{self, Reader};
pub use crate::support::operations::runner;
use crate::support::operations::{self, BEAT, CUT_OFF};
use crate::support::proxy_ports::{self, Finding};
use crate::support::rollbacks::{self, Rollback};
use crate::support::rollouts::{self, Phase, Way};
use crate::support::{
    agents, authentik, backups, catalog, container_icons, databases, forgejo, guards, image_updates, outposts, proxies,
    proxy_logs, sso_wiring,
};

const MAX_LOG: usize = 256 * 1024;

/// How much of the log of a container that didn't stay up a deploy's own log keeps.
pub(crate) const LAST_LINES: u32 = 10;

/// Said of a deploy that somebody had cancelled when its hub died.
pub(crate) const CANCELLED: &str = "Cancelled. The hub restarted before it had stopped.";

const NOT_AFTER_FAILED_RESTORE: &str =
    "The restore before this deploy failed, so it did not start. Check the service's data, then deploy again.";

const RETURN_GONE: &str = "Nothing was changed. The deployment to return to is no longer on record.";

/// Not finished: waiting behind another operation, about to start, or under way.
const ACTIVE: [&str; 3] = ["waiting", "queued", "running"];

/// About to change the service's containers, or changing them.
const UNDER_WAY: [&str; 2] = ["queued", "running"];

/// Held while an operation is recorded or a waiting deploy started, so two of them don't both
/// find the service free and one that finishes at that moment doesn't miss the waiting deploy.
/// The scheduler is another process with a lock of its own; `claim` says how those two agree.
pub(crate) static HANDOVER: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// How many containers of each service somebody starts by hand right now. No operation or backup begins
/// on one meanwhile: it could start a container on the same data, or copy what the started one writes.
/// This process goes by the count, the scheduler by the mark that `mark_in_hand` leaves.
static IN_HAND: Mutex<BTreeMap<u64, usize>> = Mutex::new(BTreeMap::new());

/// How long the mark stays without a beat: its process died, or whoever asked for the start is gone.
const IN_HAND_MINUTES: i64 = 2;

fn in_hand() -> MutexGuard<'static, BTreeMap<u64, usize>> {
    IN_HAND.lock().unwrap_or_else(PoisonError::into_inner)
}

fn in_hand_key(service_id: u64) -> String {
    format!("services:{service_id}:in-hand")
}

async fn mark_in_hand(service_id: u64) -> laravel::Result<()> {
    cache::put(
        &in_hand_key(service_id),
        operations::process(),
        IN_HAND_MINUTES.minutes(),
    )
    .await
}

/// Ask while holding `HANDOVER`, or the answer is out of date at once. Another process doesn't wait for
/// that: whoever records an operation asks once more when its row is there, and `by_hand` looks for
/// such a row once its mark is.
pub(crate) async fn is_in_hand(service_id: u64) -> laravel::Result<bool> {
    if in_hand().contains_key(&service_id) {
        return Ok(true);
    }
    let marked_by: Option<String> = cache::get(&in_hand_key(service_id)).await?;

    // Its own mark can outlast a request that was given up...
    Ok(marked_by.is_some_and(|process| process != operations::process()))
}

/// Counts for a service in `IN_HAND` until dropped, also when whoever asked for it is gone.
struct InHand(u64);

impl InHand {
    fn new(service_id: u64) -> Self {
        *in_hand().entry(service_id).or_default() += 1;
        Self(service_id)
    }
}

impl Drop for InHand {
    fn drop(&mut self) {
        let mut in_hand = in_hand();
        match in_hand.get_mut(&self.0) {
            Some(count) if *count > 1 => *count -= 1,
            _ => _ = in_hand.remove(&self.0),
        }
    }
}

/// Does `work`, which starts a container of the service, unless something goes on with the service. Then
/// the answer is `None`, and nothing begins before the work is done.
pub(crate) async fn by_hand<T>(
    service: &Service,
    hub: &Hub,
    work: impl Future<Output = T>,
) -> laravel::Result<Option<T>> {
    let held = {
        let _handover = HANDOVER.lock().await;
        if busy(service).await? {
            return Ok(None);
        }
        let held = InHand::new(service.id);
        mark_in_hand(service.id).await?;
        if busy(service).await? {
            let_go(held).await?;
            return Ok(None);
        }
        held
    };
    let done = operations::alive(None, BEAT, || mark_in_hand(service.id), work).await;
    let handover = HANDOVER.lock().await;
    if let Err(error) = let_go(held).await {
        tracing::warn!(service = service.id, %error, "The scheduler leaves this service alone for two minutes more");
    }
    drop(handover);
    // A push may have come meanwhile.
    task::background(run_waiting(service.id, hub.clone()))?;

    Ok(Some(done))
}

/// Takes the mark away with the last start on the service. For whoever holds `HANDOVER`.
async fn let_go(held: InHand) -> laravel::Result<()> {
    let service_id = held.0;
    drop(held);
    if !in_hand().contains_key(&service_id) {
        cache::forget(&in_hand_key(service_id)).await?;
    }

    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Deploy,
    Stop,
    /// Removes containers and the network; named volumes too when `volumes` is set.
    Remove {
        volumes: bool,
    },
}

impl Action {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Action::Deploy => "deploy",
            Action::Stop => "stop",
            Action::Remove { .. } => "remove",
        }
    }
}

/// Who asked for an operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// Someone in the panel.
    Manual,
    /// A push to the service's branch.
    Push,
    /// The hub itself, to follow up on something else.
    Hub,
    /// Someone returned to an earlier deployment.
    Rollback,
    /// The hub found newer images for services that asked for them.
    Update,
    /// It follows a restore, and runs what is saved: unlike `Hub` it never fetches from Git.
    Restore,
}

impl Trigger {
    pub fn name(self) -> &'static str {
        match self {
            Trigger::Manual => "manual",
            Trigger::Push => "push",
            Trigger::Hub => "hub",
            Trigger::Rollback => "rollback",
            Trigger::Update => "update",
            Trigger::Restore => "restore",
        }
    }
}

pub async fn containers(service: &Service, hub: &Hub) -> laravel::Result<Containers> {
    Server::containers_for(service.server_id, hub).await
}

/// Whether anything is going on with the service: a deploy, stop, removal or restore, one that
/// waits, or a backup, which has its containers stopped while it copies their volumes.
pub async fn busy(service: &Service) -> laravel::Result<bool> {
    Ok(unfinished(service).await? || backups::is_under_way(service.id).await?)
}

/// `busy` without backups.
pub async fn unfinished(service: &Service) -> laravel::Result<bool> {
    recover().await?;

    Deployment::query()
        .filter(Deployment::service_id.eq(service.id))
        .filter(Deployment::status.is_in(ACTIVE))
        .exists()
        .await
}

/// Whether an operation has the service's containers right now. A deploy that waits doesn't.
pub(crate) async fn is_under_way(service_id: u64) -> laravel::Result<bool> {
    recover().await?;

    Deployment::query()
        .filter(Deployment::service_id.eq(service_id))
        .filter(Deployment::status.is_in(UNDER_WAY))
        .exists()
        .await
}

/// Whether an operation on the service ended at `since` or later.
pub(crate) async fn ended_since(service_id: u64, since: Timestamp) -> laravel::Result<bool> {
    Deployment::query()
        .filter(Deployment::service_id.eq(service_id))
        .filter(Deployment::finished_at.ge(since))
        .exists()
        .await
}

/// Why an operation can't start now, for whoever asked for it.
pub async fn busy_message(service: &Service) -> laravel::Result<&'static str> {
    Ok(if backups::is_under_way(service.id).await? {
        "A backup of this service is running. Try again when it's done."
    } else {
        "Wait for the running operation to finish."
    })
}

/// Whether the hub still sets something up in the service after its last deploy ended, so what
/// that leaves in the environment is yet to come.
pub async fn finishing(service: &Service) -> laravel::Result<bool> {
    Ok(forgejo::awaits_admin(service) && follows_up(service).await?)
}

/// Whether the service's last deploy worked and the hub may still be at what comes after it.
pub(crate) async fn follows_up(service: &Service) -> laravel::Result<bool> {
    let latest = Deployment::query()
        .filter(Deployment::service_id.eq(service.id))
        .order_by(Deployment::id.desc())
        .first()
        .await?;

    // The heartbeat goes on until all of it is done...
    Ok(latest.is_some_and(|latest| latest.action == "deploy" && latest.status == "succeeded" && !is_cut_off(&latest)))
}

/// Whether the service is being removed right now, or about to be.
pub async fn being_removed(service: &Service) -> laravel::Result<bool> {
    recover().await?;

    Deployment::query()
        .filter(Deployment::service_id.eq(service.id))
        .filter(Deployment::action.eq("remove"))
        .filter(Deployment::status.is_in(ACTIVE))
        .exists()
        .await
}

/// Why a service without a Compose file isn't deployed.
pub const BLANK: &str = "Add a Compose file or a repository first.";

/// Starts the operation someone asked for without waiting for it. See `start_by`.
pub async fn start(service: &Service, action: Action, hub: Hub) -> laravel::Result<Deployment> {
    start_by(Trigger::Manual, service, action, hub).await
}

/// Starts the operation without waiting for it. A deploy that finds the service busy follows
/// what is going on; anything else is an error then, so ask `start_if_free` when that can happen.
pub async fn start_by(trigger: Trigger, service: &Service, action: Action, hub: Hub) -> laravel::Result<Deployment> {
    if action == Action::Deploy {
        return deploy_or_wait(trigger, service, hub).await;
    }

    start_now(trigger, service, action, hub)
        .await?
        .ok_or_else(|| laravel::Error::msg(format!("{} is busy with another operation", service.name)))
}

/// Starts the operation someone asked for. `None` when something else is going on with the
/// service.
pub async fn start_if_free(service: &Service, action: Action, hub: Hub) -> laravel::Result<Option<Deployment>> {
    start_now(Trigger::Manual, service, action, hub).await
}

/// Returns the service to what an earlier deployment ran. `None` when something else is going on
/// with the service. Whether it can be done is asked again once it starts.
pub async fn start_rollback(service: &Service, to: &Deployment, hub: Hub) -> laravel::Result<Option<Deployment>> {
    let claimed = claim_rollback(service, to).await?;
    if let Some(deployment) = &claimed {
        task::background(running(deployment.id, Action::Deploy, hub))?;
    }

    Ok(claimed)
}

/// Records a rollback for the caller to do with `running`. From its first moment the row names the
/// deployment it returns to, so nothing removes that or its images. `None` when something else is
/// going on with the service.
pub async fn claim_rollback(service: &Service, to: &Deployment) -> laravel::Result<Option<Deployment>> {
    let purpose = Purpose {
        restores_id: Some(to.id),
        ..Purpose::default()
    };

    claim_for(purpose, None, service, Action::Deploy.name(), Trigger::Rollback).await
}

/// Records an automatic update of the services in `images`, for the caller to do with `running`. It
/// starts from what runs, not from what is saved. `None` when something else is going on with the
/// service, or when the deployment with the ID `checked`, which the images were compared with, is no
/// longer the one that runs.
pub async fn claim_update(
    service: &Service,
    checked: u64,
    images: BTreeMap<String, ImageChange>,
) -> laravel::Result<Option<Deployment>> {
    let purpose = Purpose {
        updated_images: Some(images),
        ..Purpose::default()
    };
    let claimed = claim_for(purpose, None, service, Action::Deploy.name(), Trigger::Update).await?;
    let Some(deployment) = claimed else {
        return Ok(None);
    };

    // Only now can nothing take its place any more.
    let current = rollbacks::current(service).await;
    if !matches!(&current, Ok(Some(current)) if current.id == checked) {
        owned(&deployment)
            .filter(Deployment::status.eq("queued"))
            .delete()
            .await?;
        return current.map(|_| None);
    }

    Ok(Some(deployment))
}

/// What asking a deploy to stop did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cancellation {
    /// It had not started, and now it won't.
    Ended,
    /// It stops before its next step.
    Asked,
    /// It can't go on without its machine, and is undone once it can.
    AskedOfWaiting,
    /// Its new containers are in service, and there is no way back.
    Finishing,
    /// It had already ended.
    TooLate,
}

/// Stops a deploy: at once while it waits, and between two steps once it runs. A command is
/// never cut off, because what it leaves behind would be anyone's guess; a wait for health or a watch
/// is, within seconds.
pub async fn cancel(deployment: &mut Deployment) -> laravel::Result<Cancellation> {
    deployment.refresh().await?;
    let held = rollouts::held(deployment);
    if held.as_ref().is_some_and(|held| held.phase == Phase::Commit) {
        return Ok(Cancellation::Finishing);
    }
    // One that waits follows something that still has the containers and decides about them...
    let is_down = deployment.status == "queued" && left_by_the_last(deployment).await?.is_down();
    let row = || {
        Deployment::query()
            .filter(Deployment::id.eq(deployment.id))
            .filter(Deployment::action.eq(Action::Deploy.name()))
    };
    let not_started = row().filter(Deployment::status.is_in(["waiting", "queued"]));
    let running = row().filter(Deployment::status.eq("running"));

    let (reason, status) = match is_down {
        true => (
            format!("Cancelled before it started. {}", Left::Stopped.words()),
            Some("stopped"),
        ),
        false => ("Cancelled before it started.".to_owned(), None),
    };
    let ending = Ending::with_status(End::Cancelled(reason), status);
    if record_end(not_started, deployment, ending, String::new()).await? {
        return Ok(Cancellation::Ended);
    }
    let asked = update!(running {
        cancel_requested_at: laravel::now()
    })
    .await?;

    // It may have got to its end since it was read. That goes first then, and never sees the request.
    deployment.refresh().await?;
    if rollouts::held(deployment).is_some_and(|held| held.phase == Phase::Commit) {
        update!(Deployment::query().filter(Deployment::id.eq(deployment.id)) { cancel_requested_at: None::<Timestamp> })
            .await?;
        return Ok(Cancellation::Finishing);
    }

    Ok(match asked {
        0 => Cancellation::TooLate,
        _ if held.is_some_and(|held| held.since.is_some()) => Cancellation::AskedOfWaiting,
        _ => Cancellation::Asked,
    })
}

/// What an operation finds when it hasn't touched a container yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Left {
    Running,
    Stopped,
    /// A restore took the containers away, for its deploy to make them again.
    TakenAway,
    Unknown,
}

impl Left {
    fn is_down(self) -> bool {
        matches!(self, Left::Stopped | Left::TakenAway)
    }

    pub(crate) fn words(self) -> &'static str {
        match self {
            Left::Running => rollouts::STILL_RUNS,
            Left::Stopped | Left::TakenAway => "None of its containers runs. Deploy it to start them.",
            Left::Unknown => rollouts::UNTOUCHED,
        }
    }
}

/// How the last operation that got to the service's containers left them. A deploy that succeeded says
/// so even when it changed nothing: `rollbacks::trim` may have kept no older one. A restore takes them
/// away and leaves the service's status to the deploy that follows it.
pub(crate) async fn left_by_the_last(deployment: &Deployment) -> laravel::Result<Left> {
    let last = Deployment::query()
        .filter(Deployment::service_id.eq(deployment.service_id))
        .filter(Deployment::id.ne(deployment.id))
        .filter(Deployment::status.is_not_in(ACTIVE))
        .filter(Deployment::status.eq("succeeded") | Deployment::changed.is_null() | Deployment::changed.eq(true))
        .order_by(Deployment::id.desc())
        .first()
        .await?;

    Ok(
        match last.as_ref().map(|last| (last.action.as_str(), last.status.as_str())) {
            Some(("deploy", "succeeded")) => Left::Running,
            Some(("stop", "succeeded")) => Left::Stopped,
            Some(("restore", "succeeded")) => Left::TakenAway,
            _ => Left::Unknown,
        },
    )
}

/// How a service stands, by the last operation that got to its containers. In the order in which they
/// keep a port. Not `Service.status`: a deploy has changed that before it asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Rest {
    Stopped,
    Failed,
    Runs,
}

/// `left_by_the_last` for whoever isn't an operation of the service. A Stop or a removal that failed
/// never started a container, so what came before it still counts.
pub(crate) async fn rest_of(service: &Service) -> laravel::Result<Rest> {
    // Without the logs, which are long.
    let ended = || {
        db::table("deployments")
            .select(["id", "action", "status"])
            .filter(Deployment::service_id.eq(service.id))
            .filter(Deployment::status.is_not_in(ACTIVE))
    };
    let last = ended()
        .filter(Deployment::status.eq("succeeded") | Deployment::changed.is_null() | Deployment::changed.eq(true))
        .filter(Deployment::status.eq("succeeded") | Deployment::action.is_not_in(["stop", "remove"]))
        .order_by(Deployment::id.desc())
        .first::<(u64, String, String)>()
        .await?;
    let Some((id, action, status)) = last else {
        return Ok(Rest::Failed);
    };

    Ok(match (action.as_str(), status.as_str()) {
        ("deploy", "succeeded") => Rest::Runs,
        ("stop", "succeeded") => Rest::Stopped,
        // Its containers are gone, and the deploy that makes them again is on its way. Unless that ended.
        ("restore", "succeeded") => match ended().filter(Deployment::id.gt(id)).exists().await? {
            true => Rest::Stopped,
            false => Rest::Runs,
        },
        _ => Rest::Failed,
    })
}

async fn start_now(
    trigger: Trigger,
    service: &Service,
    action: Action,
    hub: Hub,
) -> laravel::Result<Option<Deployment>> {
    let claimed = claim(service, action.name(), trigger).await?;
    if let Some(deployment) = &claimed {
        task::background(running(deployment.id, action, hub))?;
    }

    Ok(claimed)
}

/// Deploys after a push: now, or right after the operation or backup that is running.
pub async fn start_or_wait(service: &Service, hub: Hub) -> laravel::Result<Deployment> {
    deploy_or_wait(Trigger::Push, service, hub).await
}

/// One waiting deploy is enough for any number of pushes: it reads the branch head when it
/// starts.
async fn deploy_or_wait(trigger: Trigger, service: &Service, hub: Hub) -> laravel::Result<Deployment> {
    if service.is_blank() {
        return Err(laravel::Error::msg(BLANK));
    }
    if let Some(started) = start_now(trigger, service, Action::Deploy, hub.clone()).await? {
        return Ok(started);
    }

    let _handover = HANDOVER.lock().await;
    let mut deployment = match waiting(service.id).await? {
        Some(deployment) => deployment,
        None => record(Purpose::default(), service, Action::Deploy.name(), trigger, "waiting").await?,
    };
    // What it waits for may have ended before the row could be seen...
    if let Some(id) = Box::pin(hand_over(service.id)).await? {
        task::background(running(id, Action::Deploy, hub))?;
        deployment = Deployment::find_or_fail(id).await?;
    }

    Ok(deployment)
}

/// Records an operation if nothing else is going on with the service.
///
/// The web server and the scheduler can do this at the same moment without seeing each other,
/// so each looks again once its own row is there. The older of two operations stays, and a
/// backup always does: it waits for operations that were here first (see `backups::run`).
pub(crate) async fn claim(service: &Service, action: &str, trigger: Trigger) -> laravel::Result<Option<Deployment>> {
    claim_beside(None, service, action, trigger).await
}

/// `claim` for an operation that can begin while the deploy with the ID `stuck` waits for its machine,
/// and others behind that one: a restore leaves them alone until it is sure to work.
pub(crate) async fn claim_beside(
    stuck: Option<u64>,
    service: &Service,
    action: &str,
    trigger: Trigger,
) -> laravel::Result<Option<Deployment>> {
    Box::pin(claim_for(Purpose::default(), stuck, service, action, trigger)).await
}

/// What a deploy does other than run what is saved. It is on the row from the start.
#[derive(Debug, Default)]
struct Purpose {
    restores_id: Option<u64>,
    updated_images: Option<BTreeMap<String, ImageChange>>,
}

async fn claim_for(
    purpose: Purpose,
    stuck: Option<u64>,
    service: &Service,
    action: &str,
    trigger: Trigger,
) -> laravel::Result<Option<Deployment>> {
    let in_the_way = || {
        let active = Deployment::query()
            .filter(Deployment::service_id.eq(service.id))
            .filter(Deployment::status.is_in(ACTIVE));
        match stuck {
            Some(id) => active
                .filter(Deployment::id.ne(id))
                .filter(Deployment::status.ne("waiting")),
            None => active,
        }
    };
    let _handover = HANDOVER.lock().await;
    recover().await?;
    if is_in_hand(service.id).await? || in_the_way().exists().await? || backups::is_under_way(service.id).await? {
        return Ok(None);
    }

    let deployment = record(purpose, service, action, trigger, "queued").await?;
    let overtaken = in_the_way().filter(Deployment::id.lt(deployment.id)).exists().await?;
    if overtaken || is_in_hand(service.id).await? || backups::is_under_way(service.id).await? {
        deployment.delete().await?;
        return Ok(None);
    }

    Ok(Some(deployment))
}

/// Records an operation that `running` is about to do. The service is busy from here on.
pub(crate) async fn record_queued(service: &Service, action: &str, trigger: Trigger) -> laravel::Result<Deployment> {
    record(Purpose::default(), service, action, trigger, "queued").await
}

async fn record(
    purpose: Purpose,
    service: &Service,
    action: &str,
    trigger: Trigger,
    status: &str,
) -> laravel::Result<Deployment> {
    create!(Deployment {
        service: service,
        action,
        trigger: trigger.name(),
        status,
        runner: runner(),
        heartbeat_at: laravel::now(),
        changed: Some(false),
        restores_id: purpose.restores_id,
        updated_images: purpose.updated_images.map(Json),
    })
    .await
}

/// `run`, boxed: a deploy can start others (Authentik's linked apps), and the box keeps the
/// compiler from chasing that loop. Its large parts are boxed too, or all of them together would
/// not fit on a thread's stack.
pub fn running(
    id: u64,
    action: Action,
    hub: Hub,
) -> std::pin::Pin<Box<dyn Future<Output = laravel::Result<()>> + Send>> {
    Box::pin(async move {
        let deployment = Deployment::find_or_fail(id).await?;
        let seen = deployment.clone();
        let work = Box::pin(run(deployment, action, hub.clone()));
        attended(&seen, hub, work).await
    })
}

/// Does the `work` of an operation whose row is `seen`, with a heartbeat for as long as it takes, and
/// then the deploy that waited for it.
pub(crate) async fn attended(
    seen: &Deployment,
    hub: Hub,
    work: impl Future<Output = laravel::Result<()>>,
) -> laravel::Result<()> {
    let outcome = operations::alive(seen.runner.clone(), BEAT, || beat(seen), work).await;
    // A good deploy that still has a runner was cut off in what comes after it.
    let good = started_by_its_runner(seen)
        .filter(Deployment::action.eq(Action::Deploy.name()))
        .filter(Deployment::status.eq("succeeded"));
    update!(good { runner: None::<String> }).await?;
    run_waiting(seen.service_id, hub).await?;

    outcome
}

/// The operation's row for as long as its runner has not finished it. Everything a running
/// operation writes to it goes through here.
pub(crate) fn owned(deployment: &Deployment) -> Builder<Deployment> {
    started_by_its_runner(deployment).filter(Deployment::status.is_in(ACTIVE))
}

pub(crate) fn started_by_its_runner(deployment: &Deployment) -> Builder<Deployment> {
    Deployment::query()
        .filter(Deployment::id.eq(deployment.id))
        .filter(Deployment::runner.eq(deployment.runner.clone()))
}

fn says_what_it_changed(action: &str) -> bool {
    matches!(action, "deploy" | "restore")
}

/// Takes a queued operation on. Answers false when it had been given up before it started.
pub(crate) async fn begin(deployment: &Deployment) -> laravel::Result<bool> {
    let queued = owned(deployment).filter(Deployment::status.eq("queued"));
    let begun = update!(queued {
        status: "running",
        // A deploy or restore says so itself, because it can end long before it gets to the containers...
        changed: Some(!says_what_it_changed(&deployment.action)),
    })
    .await?
        == 1;
    if !begun {
        tracing::warn!(
            deployment = deployment.id,
            "An operation did not start: it had been given up as cut off"
        );
    }

    Ok(begun)
}

/// Says the operation still runs. Goes on once the outcome is recorded, because what a deploy does
/// after that (names, sign-ins, Authentik's setup) can take minutes and another process has to
/// know that someone is still at it.
pub async fn beat(deployment: &Deployment) -> laravel::Result<()> {
    update!(started_by_its_runner(deployment) {
        heartbeat_at: laravel::now()
    })
    .await?;

    Ok(())
}

/// Asked before every step that changes something, so an operation that was given up stops.
pub(crate) async fn keep(deployment: &Deployment) -> Result<(), String> {
    operations::still_owned(&owned(deployment)).await
}

/// Reads the row again. An error once somebody else has it: with their runner in `deployment`, this
/// one would take the row for its own.
pub(crate) async fn read_again(deployment: &mut Deployment) -> Result<(), String> {
    let row = owned(deployment).first().await.map_err(|e| e.to_string())?;
    *deployment = row.ok_or(operations::LOST)?;

    Ok(())
}

/// Shows the log so far. An error once the operation was given up, so it stops there.
pub(crate) async fn save_log(deployment: &Deployment, log: &str) -> Result<(), String> {
    update!(owned(deployment) { log: Some(tail(log)) })
        .await
        .map_err(|e| e.to_string())?;

    keep(deployment).await
}

pub(crate) async fn waiting(service_id: u64) -> laravel::Result<Option<Deployment>> {
    Deployment::query()
        .filter(Deployment::service_id.eq(service_id))
        .filter(Deployment::status.eq("waiting"))
        .first()
        .await
}

/// Starts the deploys whose wait is over but that nobody handed on, because the process that ran
/// what they waited for died. For the web server, which lives long enough to finish them.
pub async fn resume_waiting(hub: &Hub) -> laravel::Result<()> {
    let services = Deployment::query()
        .filter(Deployment::status.eq("waiting"))
        .pluck(Deployment::service_id)
        .await?;

    for service_id in services {
        task::background(run_waiting(service_id, hub.clone()))?;
    }

    Ok(())
}

/// Does the deploy that waited for an operation or backup that just ended, if there is one. Not
/// in the background: the scheduler's process, which takes the nightly backups, leaves
/// background work only seconds once its tasks are done.
pub(crate) async fn run_waiting(service_id: u64, hub: Hub) -> laravel::Result<()> {
    let ready = {
        let _handover = HANDOVER.lock().await;
        Box::pin(hand_over(service_id)).await?
    };

    match ready {
        Some(id) => running(id, Action::Deploy, hub).await,
        None => Ok(()),
    }
}

/// Queues the service's waiting deploy once nothing has its containers, for the caller to run. One
/// that waited for a restore that failed ends here instead: the volumes may be half restored.
/// When what it waited for was given up and something else runs by now, it goes on waiting.
async fn hand_over(service_id: u64) -> laravel::Result<Option<u64>> {
    while !is_in_hand(service_id).await?
        && !is_under_way(service_id).await?
        && !backups::is_under_way(service_id).await?
    {
        let Some(mut deployment) = waiting(service_id).await? else {
            return Ok(None);
        };
        let still_waiting = owned(&deployment).filter(Deployment::status.eq("waiting"));
        if restore_failed_during(&deployment).await? {
            let reason = Err(NOT_AFTER_FAILED_RESTORE.to_owned());
            finish(still_waiting, &mut deployment, reason, String::new()).await?;
            return Ok(None);
        }
        let is_overtaken = Deployment::query()
            .filter(Deployment::service_id.eq(service_id))
            .filter(Deployment::id.gt(deployment.id))
            .exists()
            .await?;
        if is_overtaken {
            let Some(last) = Box::pin(put_last(&deployment, &still_waiting)).await? else {
                return Ok(None);
            };
            deployment = last;
        } else {
            let queued = update!(still_waiting {
                status: "queued",
                runner: Some(runner()),
                heartbeat_at: laravel::now(),
            })
            .await?;
            if queued == 0 {
                return Ok(None);
            }
        }
        if !is_in_hand(service_id).await? && !backups::is_under_way(service_id).await? {
            return Ok(Some(deployment.id));
        }

        // Another process began a backup or a start by hand at the same moment, and that goes first...
        deployment.refresh().await?;
        update!(owned(&deployment) { status: "waiting" }).await?;
    }

    Ok(None)
}

/// Queues a waiting deploy under a new ID, because another one was recorded and ran while it waited: the
/// deploy that follows a restore. The newest ID says what a service runs. `None` when somebody else had
/// the row.
async fn put_last(deployment: &Deployment, still_waiting: &Builder<Deployment>) -> laravel::Result<Option<Deployment>> {
    db::transaction(async |_| {
        if still_waiting.clone().delete().await? == 0 {
            return Ok(None);
        }
        let last = create!(Deployment {
            uuid: deployment.uuid,
            service_id: deployment.service_id,
            action: deployment.action.as_str(),
            trigger: deployment.trigger.clone(),
            status: "queued",
            runner: runner(),
            heartbeat_at: laravel::now(),
            changed: Some(false),
            created_at: deployment.created_at,
        })
        .await?;

        Ok(Some(last))
    })
    .await
}

async fn restore_failed_during(wait: &Deployment) -> laravel::Result<bool> {
    Deployment::query()
        .filter(Deployment::service_id.eq(wait.service_id))
        .filter(Deployment::action.eq("restore"))
        .filter(Deployment::status.eq("failed"))
        .filter(Deployment::changed.is_null() | Deployment::changed.eq(true))
        .filter(Deployment::finished_at.ge(wait.created_at))
        .exists()
        .await
}

/// Fails the operations whose hub process stopped before they finished, so they no longer
/// block the service. One another process still runs, such as the scheduler, is left alone. So is
/// a deploy that waits: nobody runs it yet, and `resume_waiting` starts it. And so is one that made
/// containers, whose only good one may still be called `next.`: `rollout_recovery` has those.
pub async fn recover() -> laravel::Result<()> {
    backups::recover().await?;
    let started = Deployment::query()
        .filter(Deployment::status.is_in(UNDER_WAY))
        .filter(Deployment::held.is_null())
        .get()
        .await?;

    for deployment in started {
        if is_cut_off(&deployment) {
            give_up(deployment).await?;
        }
    }

    Ok(())
}

pub(crate) fn is_cut_off(deployment: &Deployment) -> bool {
    operations::is_cut_off(
        deployment.runner.as_deref(),
        deployment.heartbeat_at,
        deployment.updated_at,
    )
}

/// Fails a cut-off operation, unless it showed a sign of life, started or made a container after
/// `deployment` was read. A deploy or restore that got to no container leaves the service as the last
/// operation that did.
pub async fn give_up(mut deployment: Deployment) -> laravel::Result<bool> {
    let as_seen = owned(&deployment)
        .filter(Deployment::status.eq(deployment.status.as_str()))
        .filter(Deployment::heartbeat_at.eq(deployment.heartbeat_at))
        .filter(Deployment::held.is_null());
    let log = deployment.log.take().unwrap_or_default();
    if !says_what_it_changed(&deployment.action) || deployment.changed != Some(false) {
        return finish(as_seen, &mut deployment, Err(CUT_OFF.into()), log).await;
    }

    let left = left_by_the_last(&deployment).await?;
    let is_cancelled = deployment.cancel_requested_at.is_some();
    let end = match is_cancelled {
        true => End::Cancelled(sentences(CANCELLED, left.words())),
        false => End::Failed {
            reason: CUT_OFF.to_owned(),
            left: left.words().to_owned(),
            still_runs: left == Left::Running,
        },
    };
    let status = match left {
        Left::Running => "running",
        Left::Stopped => "stopped",
        Left::TakenAway if is_cancelled => "stopped",
        Left::TakenAway | Left::Unknown => "failed",
    };

    record_end(as_seen, &mut deployment, Ending::with_status(end, Some(status)), log).await
}

/// How an operation ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum End {
    Succeeded,
    Failed {
        reason: String,
        /// How it left the containers. Empty when there is nothing to say.
        left: String,
        /// What ran before goes on as if nothing happened.
        still_runs: bool,
    },
    Cancelled(String),
    /// Failed because its owner gave it up, so it is no news to him.
    GivenUp(String),
}

impl End {
    fn failed(reason: String) -> Self {
        End::Failed {
            reason,
            left: String::new(),
            still_runs: false,
        }
    }

    fn status(&self) -> &'static str {
        match self {
            End::Succeeded => "succeeded",
            End::Failed { .. } | End::GivenUp(_) => "failed",
            End::Cancelled(_) => "cancelled",
        }
    }
}

impl From<Result<(), String>> for End {
    fn from(outcome: Result<(), String>) -> Self {
        match outcome {
            Ok(()) => End::Succeeded,
            Err(error) => End::failed(error),
        }
    }
}

/// An end and what it makes of the service and of the row.
pub(crate) struct Ending {
    pub end: End,
    /// `None` leaves the service's status as it is.
    pub service_status: Option<String>,
    /// What `Deployment.changed` becomes, if anything else.
    pub changed: Option<bool>,
}

impl Ending {
    fn with_status(end: End, status: Option<&str>) -> Self {
        Self {
            end,
            service_status: status.map(str::to_owned),
            changed: None,
        }
    }
}

/// Two sentences as one text, the first with a full stop.
pub(crate) fn sentences(first: &str, second: &str) -> String {
    let first = first.trim();
    let stop = if first.ends_with(['.', '!', '?', ':']) { "" } else { "." };

    format!("{first}{stop} {second}").trim_end().to_owned()
}

/// Why a deploy failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Failure {
    /// The Compose service it came from, when there is one.
    pub service: Option<String>,
    pub reason: String,
    /// The service's new container ran and failed, or could not be started for itself. Not when the
    /// machine refused something or stopped answering.
    pub by_container: bool,
}

impl From<String> for Failure {
    fn from(reason: String) -> Self {
        Self {
            service: None,
            reason,
            by_container: false,
        }
    }
}

impl From<&str> for Failure {
    fn from(reason: &str) -> Self {
        reason.to_owned().into()
    }
}

/// Ends an operation its own runner did.
pub(crate) async fn end(
    deployment: &mut Deployment,
    outcome: Result<(), String>,
    log: String,
) -> laravel::Result<bool> {
    finish(owned(deployment), deployment, outcome, log).await
}

/// The one way an operation on a service ends, whose row `unfinished` finds: its outcome and log,
/// and what that makes of the service. Answers false when it had already ended, because `recover`
/// gave it up or another request got here first; nothing changes then.
async fn finish(
    unfinished: Builder<Deployment>,
    deployment: &mut Deployment,
    outcome: Result<(), String>,
    log: String,
) -> laravel::Result<bool> {
    let waited = deployment.status == "waiting";
    let service_status = match (&outcome, deployment.action.as_str()) {
        // Never started, so the service runs what it ran...
        (Err(_), _) if waited => None,
        (Err(_), _) => Some("failed"),
        (Ok(()), "deploy") => Some("running"),
        // `restores` decides about one that failed, the deploy that follows about a good one...
        (Ok(()), "restore") => None,
        (Ok(()), _) => Some("stopped"),
    };

    record_end(
        unfinished,
        deployment,
        Ending::with_status(outcome.into(), service_status),
        log,
    )
    .await
}

/// Ends an operation that never touched the service, which goes on as it was.
async fn refuse(deployment: &mut Deployment, reason: String) -> laravel::Result<()> {
    let ending = Ending::with_status(End::failed(reason), None);
    record_end(owned(deployment), deployment, ending, String::new()).await?;

    Ok(())
}

pub(crate) async fn record_end(
    unfinished: Builder<Deployment>,
    deployment: &mut Deployment,
    ending: Ending,
    mut log: String,
) -> laravel::Result<bool> {
    let Ending {
        end,
        service_status,
        changed,
    } = ending;
    match &end {
        End::Succeeded => {}
        End::Failed { reason, left, .. } if left.is_empty() => log.push_str(&format!("\n✗ {reason}\n")),
        End::Failed { reason, left, .. } => log.push_str(&format!("\n✗ {}\n", sentences(reason, left))),
        End::Cancelled(reason) | End::GivenUp(reason) => log.push_str(&format!("\n✗ {reason}\n")),
    }

    // Together: the next deploy may start the moment this one has ended, and its "deploying" must
    // not be overwritten with how this one left the service.
    let ended = db::transaction(async |_| {
        let ended = update!(unfinished {
            status: end.status(),
            log: Some(tail(&log)),
            held: None::<String>,
            finished_at: laravel::now(),
        })
        .await?;
        if ended > 0 && changed.is_some() {
            update!(Deployment::query().filter(Deployment::id.eq(deployment.id)) { changed }).await?;
        }
        if ended > 0
            && let Some(status) = service_status
        {
            update!(Service::query().filter(Service::id.eq(deployment.service_id)) { status }).await?;
        }

        Ok(ended)
    })
    .await?;
    if ended == 0 {
        return Ok(false);
    }
    deployment.refresh().await?;

    if let Some(service) = Service::find(deployment.service_id).await? {
        if let Err(error) = rollbacks::trim(&service).await {
            tracing::warn!(service = service.id, %error, "Old deployments were not removed");
        }
        let kind = match deployment.action.as_str() {
            "stop" => OperationKind::Stop,
            "remove" => OperationKind::Remove,
            "restore" => OperationKind::Restore,
            _ if deployment.restores_id.is_some() => OperationKind::Rollback,
            _ => OperationKind::Deploy,
        };
        let subject = Some(service.uuid);
        match end {
            End::Succeeded => operations::announce(kind, subject, &service.name, &Ok(Vec::new())).await,
            End::Failed {
                reason,
                still_runs: true,
                ..
            } => operations::announce_undone(kind, subject, &service.name, &reason).await,
            End::Failed { reason, left, .. } => {
                let error = if left.is_empty() {
                    reason
                } else {
                    sentences(&reason, &left)
                };
                operations::announce(kind, subject, &service.name, &Err(error)).await;
            }
            End::Cancelled(_) | End::GivenUp(_) => operations::announce_cancelled(kind, subject, &service.name).await,
        }
    }

    Ok(true)
}

/// How far an operation has come.
pub(crate) struct Progress {
    pub log: String,
    /// The service's status before the operation set its own.
    pub status_before: String,
    /// Nothing asks any more whether a cancel came, so what fails now has failed.
    pub past_cancelling: bool,
    pub cancelled: bool,
}

async fn run(mut deployment: Deployment, action: Action, hub: Hub) -> laravel::Result<()> {
    let mut service = Service::find_or_fail(deployment.service_id).await?;
    if matches!(action, Action::Remove { .. })
        && let Err(reason) = refuse_if_needed(&service).await
    {
        return refuse(&mut deployment, reason).await;
    }
    let restores = match deployment.restores_id {
        Some(id) => match Deployment::find(id).await? {
            Some(to) => Some(to),
            // Removed between the click and the claim.
            None => return refuse(&mut deployment, RETURN_GONE.into()).await,
        },
        None => None,
    };
    if let Some(to) = &restores
        && let Some(reason) = Box::pin(rollbacks::refusal(&hub, &service, to)).await?
    {
        return refuse(&mut deployment, format!("Nothing was changed. {reason}")).await;
    }
    if !begin(&deployment).await? {
        return Ok(());
    }
    let mut progress = Progress {
        log: String::new(),
        status_before: service.status.clone(),
        past_cancelling: false,
        cancelled: false,
    };
    let status = match deployment.trigger.as_deref() == Some(Trigger::Update.name()) {
        true => "updating",
        false => "deploying",
    };
    update!(service { status }).await?;

    let outcome = Box::pin(attempt(
        &mut service,
        action,
        &hub,
        &deployment,
        restores.as_ref(),
        &mut progress,
    ))
    .await;
    let way = match (outcome, action) {
        (Ok(()), Action::Deploy) => match read_again(&mut deployment).await {
            Ok(()) => Box::pin(rollouts::settle(&hub, &mut deployment, progress.log)).await?,
            Err(_) => Way::Lost,
        },
        (Err(failure), Action::Deploy) => {
            let way = Box::pin(call_off(&hub, &service, &mut deployment, failure, progress)).await?;
            if way != Way::Lost {
                return Ok(());
            }
            way
        }
        (outcome, _) => {
            let outcome = outcome.map_err(|failure| failure.reason);
            let succeeded = outcome.is_ok();
            let ended = end(&mut deployment, outcome, progress.log).await?;
            if ended && !succeeded {
                return Ok(());
            }
            if ended { Way::Ended } else { Way::Lost }
        }
    };
    match way {
        Way::Ended => {}
        Way::LetGo => return Ok(()),
        Way::Lost => {
            tracing::warn!(
                deployment = deployment.id,
                "An operation ended after it had been given up as cut off"
            );
            return Ok(());
        }
    }

    match action {
        Action::Remove { .. } => {
            let removed = service.clone();
            sso_wiring::removing(&removed).await?;
            outposts::delete_service(&hub, service).await?;
            // Another T3 Code takes over when that was the main one...
            agents::main_or_oldest().await?;
            authentik::forget_removed_later(&hub, &removed)?;
            proxy_logs::grafana_changed(&hub, &removed).await?;
        }
        Action::Deploy => {
            service.refresh().await?;
            Box::pin(follow_up(&hub, &service, &mut deployment)).await?;
        }
        Action::Stop => {}
    }

    Ok(())
}

/// Ends a deploy that failed or was cancelled: with the containers it found, whatever it had done
/// to them by then.
async fn call_off(
    hub: &Hub,
    service: &Service,
    deployment: &mut Deployment,
    failure: Failure,
    mut progress: Progress,
) -> laravel::Result<Way> {
    let mut reason = failure.reason;
    // It would have stopped after that step anyway, and whoever cancelled it expects no alarm...
    if !progress.cancelled && !progress.past_cancelling && is_cancelled(deployment).await {
        progress.cancelled = true;
        reason = format!("Cancelled. The step that still ran failed: {reason}");
    }
    if read_again(deployment).await.is_err() {
        return Ok(Way::Lost);
    }
    // Before it held anything, no image was under suspicion.
    let is_to_blame = failure.by_container && !progress.cancelled;
    let blamed = failure.service.as_deref().filter(|_| is_to_blame);
    if deployment.held.is_some()
        && let Err(error) = image_updates::blame(deployment, blamed).await
    {
        tracing::error!(deployment = deployment.id, %error, "Every image of an update counts as bad");
    }
    if deployment.restores_id.is_some() {
        progress
            .log
            .push_str("▸ The Compose file and variables stay as they were before the rollback\n");
    }

    match rollouts::held(deployment).map(|held| held.phase) {
        Some(Phase::Switch) => {
            if rollouts::call_off(deployment, &reason, progress.cancelled)
                .await
                .is_err()
            {
                return Ok(Way::Lost);
            }
            return rollouts::undo(hub, deployment, progress.log).await;
        }
        // The new containers are good and somebody will finish it...
        Some(Phase::Commit) => return rollouts::settle(hub, deployment, progress.log).await,
        Some(Phase::Prepare) => {
            let cleared = match containers(service, hub).await {
                Ok(containers) => rollouts::drop_trials(&containers, &service.app_name, deployment).await,
                Err(error) => Err(error.to_string()),
            };
            match cleared {
                Ok(()) => {}
                // A new container may start with the machine, beside the one that runs, so somebody has to
                // come back for it.
                Err(_) if rollouts::held(deployment).is_some_and(|held| held.armed) => {
                    let noted = rollouts::call_off(deployment, &reason, progress.cancelled).await;
                    return match noted {
                        Ok(()) => rollouts::undo(hub, deployment, progress.log).await,
                        Err(_) => Ok(Way::Lost),
                    };
                }
                Err(error) => progress.log.push_str(&format!(
                    "! The next deploy removes the containers this one made: {error}\n"
                )),
            }
        }
        None => {}
    }

    let left = left_by_the_last(deployment).await?;
    let before = progress.status_before.as_str();
    let status = match (left, progress.cancelled) {
        (Left::Stopped | Left::TakenAway, true) => "stopped".to_owned(),
        (Left::TakenAway, false) => "failed".to_owned(),
        (Left::Stopped, false) if before != "stopped" => "failed".to_owned(),
        (_, true) if before == "new" => before.to_owned(),
        _ => rollouts::status_after(before, false),
    };
    let end = match progress.cancelled {
        true => End::Cancelled(sentences(&reason, left.words())),
        false => End::Failed {
            reason,
            left: left.words().to_owned(),
            still_runs: left == Left::Running,
        },
    };
    let ended = record_end(
        owned(deployment),
        deployment,
        Ending::with_status(end, Some(&status)),
        progress.log,
    )
    .await?;

    Ok(if ended { Way::Ended } else { Way::Lost })
}

/// What the rest of the hub does once a deploy worked, each with a line in the log.
pub(crate) async fn follow_up(hub: &Hub, service: &Service, deployment: &mut Deployment) -> laravel::Result<()> {
    if deployment.status != "succeeded" {
        return Ok(());
    }
    if let Err(error) = databases::follow_running(service).await {
        append_log(deployment, &format!("! Databases: {error}")).await?;
    }
    match proxies::ensure_internal(hub, service).await {
        Ok(Some(report)) => append_log(deployment, &report).await?,
        Ok(None) => {}
        Err(error) => append_log(deployment, &format!("! WireGuard name: {error}")).await?,
    }
    match Box::pin(proxies::follow_ports(hub, service, deployment)).await {
        Ok(Some(report)) => append_log(deployment, &report).await?,
        Ok(None) => {}
        Err(error) => append_log(deployment, &format!("! WireGuard name: {error}")).await?,
    }
    match agents::deployed(hub, service).await {
        Ok(Some(report)) => append_log(deployment, &report).await?,
        Ok(None) => {}
        Err(error) => append_log(deployment, &format!("! T3 Code: {error}")).await?,
    }
    // Before the sign-in through Authentik, which could take the admin's name first...
    match forgejo::deployed(hub, service).await {
        Ok(Some(report)) => append_log(deployment, &report).await?,
        Ok(None) => {}
        Err(error) => append_log(deployment, &format!("! Forgejo admin: {error}")).await?,
    }
    match authentik::deployed(hub, service).await {
        Ok(Some(report)) => append_log(deployment, &report).await?,
        Ok(None) => {}
        Err(error) => append_log(deployment, &format!("! Authentik: {error}")).await?,
    }
    match outposts::deployed(hub, service).await {
        Ok(Some(report)) => append_log(deployment, &report).await?,
        Ok(None) => {}
        Err(error) => append_log(deployment, &format!("! Outposts: {error}")).await?,
    }
    match proxy_logs::grafana_changed(hub, service).await {
        Ok(Some(report)) => append_log(deployment, &report).await?,
        Ok(None) => {}
        Err(error) => append_log(deployment, &format!("! Proxy logs: {error}")).await?,
    }
    match container_icons::refresh(hub, service).await {
        Ok(Some(report)) => append_log(deployment, &report).await?,
        Ok(None) => {}
        Err(error) => append_log(deployment, &format!("! Container icons: {error}")).await?,
    }

    Ok(())
}

async fn attempt(
    service: &mut Service,
    action: Action,
    hub: &Hub,
    deployment: &Deployment,
    restores: Option<&Deployment>,
    progress: &mut Progress,
) -> Result<(), Failure> {
    keep(deployment).await?;
    if action != Action::Deploy {
        guards::close_before(hub, service, action, None).await?;
        let plan = plan(service, action, hub, deployment).await?;
        Box::pin(execute(plan, deployment, progress)).await?;
        if matches!(action, Action::Remove { .. }) {
            // Last, so a removal that fails leaves a service that still has its domains...
            proxies::detach(hub, service).await.map_err(|e| e.to_string())?;
        }
        return Ok(());
    }

    let mut rollback = None;
    let trigger = deployment.trigger.as_deref();
    let source = if let Some(to) = restores {
        rollback = Some(Box::pin(Rollback::begin(service, to, deployment)).await?);
        to.git_source.clone()
    } else if trigger == Some(Trigger::Update.name()) {
        start_from_what_runs(service, deployment).await?
    } else {
        Box::pin(bring_up_to_date(service, hub, &mut progress.log))
            .await
            .map_err(|e| e.to_string())?;
        // What a restore brought back belongs to the file as it is saved.
        if service.source().is_some() && trigger != Some(Trigger::Restore.name()) {
            stop_if_asked(deployment, progress, "the fetch from Git").await?;
            Box::pin(pull(service, hub, deployment, &mut progress.log)).await?;
        }
        Repository::of(service).await.map_err(|e| e.to_string())?.map(Json)
    };
    keep(deployment).await?;
    remember(service, source, deployment).await?;
    stop_if_asked(deployment, progress, "the first step").await?;
    let (stack, doubts) = stack_to_deploy(service).await?;
    for doubt in doubts {
        progress.log.push_str(&format!("! {doubt}\n"));
    }
    guards::close_before(hub, service, action, Some(&stack)).await?;

    Box::pin(rollouts::roll_out(
        service,
        stack,
        hub,
        deployment,
        rollback.as_ref(),
        progress,
    ))
    .await
}

pub(crate) const DEPLOY_ONCE: &str = "The hub doesn't know what runs. Deploy it once more, then the hub can update it.";

/// The Compose file of what the service runs, by its current deployment, or why the hub can't tell.
pub(crate) fn what_runs(service: &Service, current: &Deployment) -> Result<String, &'static str> {
    let compose = current
        .compose
        .clone()
        .filter(|_| current.server_id == service.server_id && !rollouts::placement(current).is_empty());

    compose.ok_or(DEPLOY_ONCE)
}

/// Gives `service` the Compose file, variables and commit that run, here and not in the database.
/// What is saved may hold an edit nobody deployed, or a fetch whose deploy failed. Returns the
/// repository that Compose file came from.
async fn start_from_what_runs(
    service: &mut Service,
    deployment: &Deployment,
) -> Result<Option<Json<Repository>>, String> {
    let current = rollbacks::current(service).await.map_err(|e| e.to_string())?;
    let current = current.ok_or(DEPLOY_ONCE)?;
    let compose = what_runs(service, &current)?;
    let Some(Json(images)) = deployment.updated_images.as_ref().filter(|images| !images.0.is_empty()) else {
        return Err("There is nothing to update.".into());
    };
    service.compose = image_updates::with_versions(&compose, images)?;
    service.env = current.env;
    service.commit = current.commit;

    Ok(current.git_source)
}

/// Whether someone wants a running deploy stopped. A question that didn't get through says no, as
/// in `operations::still_owned`.
async fn is_cancelled(deployment: &Deployment) -> bool {
    owned(deployment)
        .filter(Deployment::cancel_requested_at.is_not_null())
        .exists()
        .await
        .unwrap_or_else(|error| {
            tracing::warn!(%error, "A running deploy could not ask whether it was cancelled");
            false
        })
}

/// Asked between two steps of a deploy, and while it only waits or watches: an error, and `cancelled`
/// set, once someone wants it stopped.
pub(crate) async fn stop_if_asked(deployment: &Deployment, progress: &mut Progress, next: &str) -> Result<(), Failure> {
    if !is_cancelled(deployment).await {
        return Ok(());
    }
    progress.cancelled = true;

    Err(format!("Cancelled before {next}.").into())
}

/// Keeps what is about to be deployed on the deployment's row, for a rollback.
async fn remember(service: &Service, source: Option<Json<Repository>>, deployment: &Deployment) -> Result<(), String> {
    update!(owned(deployment) {
        compose: Some(service.compose.clone()),
        env: service.env.clone(),
        commit: service.commit.clone(),
        git_source: source,
        server_id: service.server_id,
    })
    .await
    .map_err(|e| e.to_string())?;

    keep(deployment).await
}

/// Something may have been connected between the click on Remove and now.
async fn refuse_if_needed(service: &Service) -> Result<(), String> {
    let dependents = authentik::dependents(service).await.map_err(|e| e.to_string())?;
    if dependents.is_empty() {
        return Ok(());
    }

    Err(format!(
        "{} is still the sign-in for {}. Nothing was removed; disconnect them first.",
        service.name,
        dependents.join(", ")
    ))
}

/// Lets the parts of the hub that write a service's Compose file bring it up to date first.
async fn bring_up_to_date(service: &mut Service, hub: &Hub, log: &mut String) -> laravel::Result<()> {
    // The deployment is about to keep a copy of the variables...
    authentik::forget_first_admin(service).await?;
    agents::keep_current(service).await?;
    let changes = [
        catalog::keep_current(service).await?,
        authentik::keep_current(hub, service).await?,
        outposts::keep_current(hub, service).await?,
        proxy_logs::upgrade(service).await?,
    ];
    for line in changes.into_iter().flatten() {
        log.push_str(&format!("{line}\n"));
    }

    Ok(())
}

/// The service's file and variables as `bring_up_to_date` would leave them, as far as its ports go.
/// Writes nothing, so a restore can ask for another machine than the service is on.
pub(crate) async fn brought_up_to_date(service: &Service) -> laravel::Result<(String, String)> {
    if let Some(current) = agents::current(service).await? {
        return Ok(current);
    }

    Ok(match catalog::due(service).await?.0 {
        Some(due) => (due.compose, due.env),
        None => (
            service.compose.clone(),
            service.env.as_deref().cloned().unwrap_or_default(),
        ),
    })
}

async fn append_log(deployment: &mut Deployment, line: &str) -> laravel::Result<()> {
    let log = format!("{}\n{line}\n", deployment.log.as_deref().unwrap_or_default());
    update!(deployment { log: Some(tail(&log)) }).await
}

/// A service that deploys from a repository fetches its Compose file again before every deploy.
/// The service's own version of it, if there is one, stays in force.
async fn pull(service: &mut Service, hub: &Hub, deployment: &Deployment, log: &mut String) -> Result<(), String> {
    let Some(source) = service.source() else {
        return Ok(());
    };
    let reader = Reader::of(hub, service).await.map_err(|e| e.to_string())?;

    log.push_str(&format!(
        "▸ Fetch {} from {} ({})\n",
        source.path, source.origin, source.branch
    ));
    let snapshot = reader.snapshot(&source).await.map_err(|e| e.to_string())?;
    log.push_str(&format!("  commit {}\n", short(&snapshot.commit)));
    let in_force = git::in_force(service, &source, &snapshot)
        .await
        .map_err(|e| e.to_string())?;
    if in_force.overridden {
        log.push_str(&format!(
            "▸ Your version of {} is used, not the repository's\n",
            source.path
        ));
    }
    if snapshot.compose.is_none() {
        log.push_str(&format!("! The repository no longer has {}\n", source.path));
    } else if in_force.changed {
        log.push_str(&changed_since(&source.path));
    }

    keep(deployment).await?;
    // Another repository may have been connected during the fetch, or none any more. In one statement, so
    // nobody can change that between the look and the write.
    let written = update!(still_from(service) {
        compose: in_force.compose,
        repository_compose: snapshot.compose,
        commit: Some(snapshot.commit),
    })
    .await
    .map_err(|e| e.to_string())?;
    if written == 0 {
        return Err("The source of this service was changed while it was fetched. Deploy again.".into());
    }
    service.refresh().await.map_err(|e| e.to_string())?;
    for name in databases::adopt_detected(service).await.map_err(|e| e.to_string())? {
        log.push_str(&format!("  {name} runs a database: now managed, so backups dump it\n"));
    }

    Ok(())
}

/// The service's row for as long as it names the source that `service` was read with.
fn still_from(service: &Service) -> Builder<Service> {
    Service::query()
        .filter(Service::id.eq(service.id))
        .filter(Service::git_provider_id.eq(service.git_provider_id))
        .filter(Service::repository.eq(service.repository.clone()))
        .filter(Service::git_url.eq(service.git_url.clone()))
        .filter(Service::branch.eq(service.branch.clone()))
        .filter(Service::compose_path.eq(service.compose_path.clone()))
}

fn changed_since(path: &str) -> String {
    format!("! The repository's {path} changed since you overrode it\n")
}

/// Copies the repository, at the commit just fetched, to the machine that builds the images.
/// The hub downloads it with its token and hands the server only the files.
pub(crate) async fn upload_source(
    service: &Service,
    containers: &Containers,
    stack: &mut Stack,
    hub: &Hub,
    deployment: &Deployment,
    log: &mut String,
) -> Result<(), String> {
    let (Some(source), Some(commit)) = (service.source(), service.commit.as_deref()) else {
        return Err("Building images needs the service to deploy from a Git repository.".into());
    };
    let reader = Reader::of(hub, service).await.map_err(|e| e.to_string())?;

    let compose_dir = source.path.rsplit_once('/').map_or("", |(dir, _)| dir);
    // A name of its own: a deploy that was given up may still write to and remove its folder...
    let workdir = hub
        .data_dir()
        .join("builds")
        .join(format!("{}-{}", service.app_name, deployment.id));
    tokio::fs::create_dir_all(&workdir).await.map_err(|e| e.to_string())?;
    let archive = workdir.join("source.tar.gz");

    log.push_str(&format!("▸ Download {} at {}\n", source.origin, short(commit)));
    let built = async {
        let size = reader
            .archive(&source, commit, &archive)
            .await
            .map_err(|e| e.to_string())?;
        log.push_str(&format!("  {:.1} MB\n", size as f64 / 1e6));
        let archive = with_overrides(service, archive, log).await?;
        log.push_str("▸ Copy it to the build machine\n");
        // The volume it goes to is the service's, and so its successor's...
        keep(deployment).await?;
        containers
            .prepare_builds(stack, compose_dir, &archive)
            .await
            .map_err(|e| e.to_string())
    }
    .await;
    let _ = tokio::fs::remove_dir_all(&workdir).await;
    log.push_str(&built?);

    Ok(())
}

/// Puts the service's own files in place of the repository's.
async fn with_overrides(service: &Service, archive: PathBuf, log: &mut String) -> Result<PathBuf, String> {
    let own = git::overrides(service).await.map_err(|e| e.to_string())?;
    if own.is_empty() {
        return Ok(archive);
    }

    let files: BTreeMap<PathBuf, Vec<u8>> = own
        .iter()
        .map(|file| (PathBuf::from(&file.path), file.content.as_bytes().to_vec()))
        .collect();
    let overlaid = archive.with_file_name("overlaid.tar.gz");
    let (from, to) = (archive, overlaid.clone());
    let replaced = tokio::task::spawn_blocking(move || archive::overlay(&from, &to, &files))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    for mut file in own {
        log.push_str(&format!("▸ Use your version of {}\n", file.path));
        let original = replaced.get(Path::new(&file.path)).map(Vec::as_slice);
        git::note_original(&mut file, original)
            .await
            .map_err(|e| e.to_string())?;
        if file.was_outdated() {
            log.push_str(&changed_since(&file.path));
        }
    }

    Ok(overlaid)
}

fn short(commit: &str) -> &str {
    commit.get(..12).unwrap_or(commit)
}

/// What a deploy starts, ports bound to the machine's own address. Everything that decides about
/// a deploy has to look at this one: it knows the variables of the project's databases. With it comes
/// what is doubtful about its ports.
async fn stack_to_deploy(service: &Service) -> Result<(Stack, Vec<String>), String> {
    let links = databases::links(service).await.map_err(|e| e.to_string())?;
    let mut stack = links.stack(service).map_err(|e| e.to_string())?;
    let doubts = check_ports(service, &stack).await?;
    stack.check_environments().map_err(|e| e.to_string())?;
    if let Some(address) = proxies::upstream(service).await.map_err(|e| e.to_string())? {
        stack.bind_ports_to(address);
    }

    Ok((stack, doubts))
}

/// Refuses `stack`, read from `service.compose`, when somebody else has one of its ports. Answers with
/// what is only doubtful.
pub(crate) async fn check_ports(service: &Service, stack: &Stack) -> Result<Vec<String>, String> {
    let (errors, doubts): (Vec<_>, Vec<_>) = Box::pin(proxy_ports::findings(service, stack, &service.compose))
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .partition(Finding::is_error);
    let said = |findings: Vec<Finding>| findings.into_iter().map(|finding| finding.message).collect::<Vec<_>>();

    match errors.is_empty() {
        true => Ok(said(doubts)),
        false => Err(said(errors).join(" ")),
    }
}

/// `check_ports` for a deploy that has everything ready: a pull or a build takes long enough for somebody
/// to get one of its ports.
pub(crate) async fn check_ports_again(service: &Service) -> Result<(), String> {
    let links = databases::links(service).await.map_err(|e| e.to_string())?;
    // It could be read when the deploy began, and that is what is deployed.
    match links.stack(service) {
        Ok(stack) => check_ports(service, &stack).await.map(drop),
        Err(_) => Ok(()),
    }
}

/// What a stop or a removal is about to do on the service's machine.
struct Plan {
    containers: Containers,
    steps: Vec<Step>,
}

/// Decides the steps of a stop or a removal. No container of the service is touched yet.
async fn plan(service: &Service, action: Action, hub: &Hub, deployment: &Deployment) -> Result<Plan, String> {
    let containers = containers(service, hub).await.map_err(|e| e.to_string())?;
    let existing: Vec<String> = containers
        .stack_containers(&service.app_name)
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|container| container.name)
        .collect();
    let steps = match action {
        Action::Remove { volumes } => {
            let owned = if volumes {
                owned_volumes(service, &containers).await?
            } else {
                Vec::new()
            };
            // Closing the guards and listing the volumes can take a while.
            keep(deployment).await?;
            // A volume whose files somebody has open would stay, and nobody would be told.
            containers.remove_helpers(&owned).await.map_err(|e| e.to_string())?;
            compose::remove_steps(&service.app_name, &existing, &owned)
        }
        _ => compose::stop_steps(&existing),
    };

    Ok(Plan { containers, steps })
}

/// The volumes a removal takes along: those of the file that runs, those of the saved one, and
/// what the machine has under the service's label, because a deploy that failed since may have
/// made one that neither names. A file that can't be read adds none.
async fn owned_volumes(service: &Service, containers: &Containers) -> Result<Vec<String>, String> {
    let links = databases::links(service).await.map_err(|e| e.to_string())?;
    let mut owned: BTreeSet<String> = links
        .stack(service)
        .map(|stack| stack.backed_up_volumes())
        .unwrap_or_default()
        .into_iter()
        .collect();
    if let Ok(running) = Running::of(service).await.map_err(|e| e.to_string())? {
        owned.extend(running.stack.backed_up_volumes());
    }
    let there = containers
        .volumes()
        .await
        .map_err(|error| format!("Nothing was removed: its volumes could not be listed. {error}"))?;
    owned.extend(
        there
            .into_iter()
            .filter(|volume| volume.labels.get(compose::STACK_LABEL) == Some(&service.app_name))
            .map(|volume| volume.name),
    );

    Ok(owned.into_iter().collect())
}

async fn execute(plan: Plan, deployment: &Deployment, progress: &mut Progress) -> Result<(), String> {
    let log = &mut progress.log;
    keep(deployment).await?;
    for step in plan.steps {
        log.push_str(&format!("▸ {}\n", step.title));
        run_step(&plan.containers, &step, log).await?;
        save_log(deployment, log).await?;
    }

    Ok(())
}

/// Adds what depends on the machine the stack goes to, and tells what the owner should know.
pub(crate) async fn fit_to_machine(
    stack: &mut Stack,
    service: &Service,
    containers: &Containers,
    log: &mut String,
) -> Result<(), String> {
    stack.runtime = containers.runtime();
    stack.extra_hosts = proxies::internal_hosts()
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|(address, name)| (name, address.to_string()))
        .collect();
    let on_the_network = proxies::upstream(service).await.map_err(|e| e.to_string())?.is_some();
    if !on_the_network && stack.services.iter().any(|s| !s.ports.is_empty()) {
        log.push_str("! This machine isn't in the WireGuard network, so its ports listen on every interface.\n");
    }
    for warning in &stack.warnings {
        log.push_str(&format!("! {warning}\n"));
    }

    Ok(())
}

async fn run_step(containers: &Containers, step: &Step, log: &mut String) -> Result<(), String> {
    match containers.step(step).await {
        Ok(output) => {
            push_output(log, &output);
            Ok(())
        }
        Err(error) if step.may_fail => {
            log.push_str(&format!("  (skipped: {error})\n"));
            Ok(())
        }
        Err(error) => Err(error.to_string()),
    }
}

pub(crate) fn push_output(log: &mut String, output: &str) {
    for line in output.lines().filter(|l| !l.trim().is_empty()) {
        log.push_str("  ");
        log.push_str(line);
        log.push('\n');
    }
}

/// Keeps the end of a long log, where the failure is.
pub(crate) fn tail(log: &str) -> String {
    if log.len() <= MAX_LOG {
        return log.to_owned();
    }

    let mut start = log.len() - MAX_LOG;
    while !log.is_char_boundary(start) {
        start += 1;
    }
    format!("…\n{}", &log[start..])
}
