//! Deploys, stops and removals of a service. Each one is a `Deployment` row whose log grows
//! step by step while the work runs in the background, so the page can follow it.
//!
//! Background work, not a queued job: the hub runs no queue worker. A deploy cut short by a hub
//! restart is marked failed the next time anyone looks, and is simply deployed again. One that
//! still waited then is not lost: `resume_waiting` starts it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use hub_ops::archive;
use hub_ops::compose::{self, Step};
use hub_ops::{Container, Containers, Stack, VolumeKind};
use laravel::db::{self, Builder, Json};
use laravel::model::{create, update};
use laravel::task;
use laravel::time::Timestamp;

use crate::config::hub::Hub;
use crate::events::OperationKind;
use crate::http::handlers::operation_logs;
use crate::models::{Deployment, Server, Service};
use crate::support::git::{self, Reader};
use crate::support::notifications::{self, Kind, Message};
pub use crate::support::operations::runner;
use crate::support::operations::{self, BEAT, CUT_OFF};
use crate::support::rollbacks::{self, Rollback};
use crate::support::{
    agents, authentik, backups, catalog, container_icons, databases, forgejo, guards, outposts, proxies, proxy_logs,
    sso_wiring,
};

const MAX_LOG: usize = 256 * 1024;

/// How much of the log of a container that didn't stay up a deploy's own log keeps.
const LAST_LINES: u32 = 10;

const NOT_AFTER_FAILED_RESTORE: &str =
    "The restore before this deploy failed, so it did not start. Check the service's data, then deploy again.";

/// Not finished: waiting behind another operation, about to start, or under way.
const ACTIVE: [&str; 3] = ["waiting", "queued", "running"];

/// About to change the service's containers, or changing them.
const UNDER_WAY: [&str; 2] = ["queued", "running"];

/// Held while an operation is recorded or a waiting deploy started, so two of them don't both
/// find the service free and one that finishes at that moment doesn't miss the waiting deploy.
/// The scheduler is another process with a lock of its own; `claim` says how those two agree.
pub(crate) static HANDOVER: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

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
    /// Someone, or the hub after a deploy that failed, returned to an earlier deployment.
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
    let claimed = claim(service, Action::Deploy.name(), Trigger::Rollback).await?;
    let Some(mut deployment) = claimed else {
        return Ok(None);
    };
    update!(deployment {
        restores_id: Some(to.id)
    })
    .await?;
    task::background(running(deployment.id, Action::Deploy, hub))?;

    Ok(Some(deployment))
}

/// What asking a deploy to stop did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cancellation {
    /// It had not started, and now it won't.
    Ended,
    /// It stops before its next step.
    Asked,
    /// It had already ended.
    TooLate,
}

/// Stops a deploy: at once while it waits, and between two steps once it runs. A step is never
/// cut off, because what it leaves behind would be anyone's guess.
pub async fn cancel(deployment: &mut Deployment) -> laravel::Result<Cancellation> {
    deployment.refresh().await?;
    // One that waits follows something that still has the containers and decides about them...
    let is_down = deployment.status == "queued" && left_by_the_last(deployment).await? == Left::Down;
    let row = || {
        Deployment::query()
            .filter(Deployment::id.eq(deployment.id))
            .filter(Deployment::action.eq(Action::Deploy.name()))
    };
    let not_started = row().filter(Deployment::status.is_in(["waiting", "queued"]));
    let running = row().filter(Deployment::status.eq("running"));

    let (reason, status) = match is_down {
        true => (
            format!("Cancelled before it started. {}", Left::Down.words()),
            Some("stopped"),
        ),
        false => ("Cancelled before it started.".to_owned(), None),
    };
    if record_end(not_started, deployment, End::Cancelled(reason), String::new(), status).await? {
        return Ok(Cancellation::Ended);
    }
    let asked = update!(running {
        cancel_requested_at: laravel::now()
    })
    .await?;

    Ok(match asked {
        0 => Cancellation::TooLate,
        _ => Cancellation::Asked,
    })
}

/// What an operation finds when it hasn't touched a container yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Left {
    Running,
    /// Stopped by hand, or taken away by a restore.
    Down,
    Unknown,
}

impl Left {
    fn words(self) -> &'static str {
        match self {
            Left::Running => "No container was touched: what ran before still runs.",
            Left::Down => "None of its containers runs. Deploy it to start them.",
            Left::Unknown => "No container was touched.",
        }
    }
}

/// How the last operation that got to the service's containers left them. A restore takes them
/// away and leaves the service's status to the deploy that follows it.
async fn left_by_the_last(deployment: &Deployment) -> laravel::Result<Left> {
    let last = Deployment::query()
        .filter(Deployment::service_id.eq(deployment.service_id))
        .filter(Deployment::id.ne(deployment.id))
        .filter(Deployment::status.is_not_in(ACTIVE))
        .filter(Deployment::changed.is_null() | Deployment::changed.eq(true))
        .order_by(Deployment::id.desc())
        .first()
        .await?;

    Ok(
        match last.as_ref().map(|last| (last.action.as_str(), last.status.as_str())) {
            Some(("deploy", _)) => Left::Running,
            Some(("stop" | "restore", "succeeded")) => Left::Down,
            _ => Left::Unknown,
        },
    )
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
    if let Some(started) = start_now(trigger, service, Action::Deploy, hub.clone()).await? {
        return Ok(started);
    }

    let _handover = HANDOVER.lock().await;
    let mut deployment = match waiting(service.id).await? {
        Some(deployment) => deployment,
        None => record(service, Action::Deploy.name(), trigger, "waiting").await?,
    };
    // What it waits for may have ended before the row could be seen...
    if let Some(id) = hand_over(service.id).await? {
        task::background(running(id, Action::Deploy, hub))?;
        deployment.refresh().await?;
    }

    Ok(deployment)
}

/// Records an operation if nothing else is going on with the service.
///
/// The web server and the scheduler can do this at the same moment without seeing each other,
/// so each looks again once its own row is there. The older of two operations stays, and a
/// backup always does: it waits for operations that were here first (see `backups::run`).
pub(crate) async fn claim(service: &Service, action: &str, trigger: Trigger) -> laravel::Result<Option<Deployment>> {
    let _handover = HANDOVER.lock().await;
    if busy(service).await? {
        return Ok(None);
    }

    let deployment = record_queued(service, action, trigger).await?;
    let overtaken = Deployment::query()
        .filter(Deployment::service_id.eq(service.id))
        .filter(Deployment::status.is_in(ACTIVE))
        .filter(Deployment::id.lt(deployment.id))
        .exists()
        .await?;
    if overtaken || backups::is_under_way(service.id).await? {
        deployment.delete().await?;
        return Ok(None);
    }

    Ok(Some(deployment))
}

/// Records an operation that `running` is about to do. The service is busy from here on.
pub(crate) async fn record_queued(service: &Service, action: &str, trigger: Trigger) -> laravel::Result<Deployment> {
    record(service, action, trigger, "queued").await
}

async fn record(service: &Service, action: &str, trigger: Trigger, status: &str) -> laravel::Result<Deployment> {
    create!(Deployment {
        service: service,
        action,
        trigger: trigger.name(),
        status,
        runner: runner(),
        heartbeat_at: laravel::now(),
        changed: Some(false),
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
        let (seen, runner) = (deployment.clone(), deployment.runner.clone());
        let work = Box::pin(run(deployment, action, hub.clone()));
        let outcome = operations::alive(runner, BEAT, || beat(&seen), work).await;
        run_waiting(seen.service_id, hub).await?;
        outcome
    })
}

/// The operation's row for as long as its runner has not finished it. Everything a running
/// operation writes to it goes through here.
fn owned(deployment: &Deployment) -> Builder<Deployment> {
    started_by_its_runner(deployment).filter(Deployment::status.is_in(ACTIVE))
}

fn started_by_its_runner(deployment: &Deployment) -> Builder<Deployment> {
    Deployment::query()
        .filter(Deployment::id.eq(deployment.id))
        .filter(Deployment::runner.eq(deployment.runner.clone()))
}

/// Takes a queued operation on. Answers false when it had been given up before it started.
pub(crate) async fn begin(deployment: &Deployment) -> laravel::Result<bool> {
    let queued = owned(deployment).filter(Deployment::status.eq("queued"));
    let begun = update!(queued {
        status: "running",
        // A deploy says so itself, because it can end long before it gets to the containers...
        changed: Some(deployment.action != Action::Deploy.name()),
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

/// Shows the log so far. An error once the operation was given up, so it stops there.
async fn save_log(deployment: &Deployment, log: &str) -> Result<(), String> {
    update!(owned(deployment) { log: Some(tail(log)) })
        .await
        .map_err(|e| e.to_string())?;

    keep(deployment).await
}

async fn waiting(service_id: u64) -> laravel::Result<Option<Deployment>> {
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
        hand_over(service_id).await?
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
    while !is_under_way(service_id).await? && !backups::is_under_way(service_id).await? {
        let Some(mut deployment) = waiting(service_id).await? else {
            return Ok(None);
        };
        let still_waiting = owned(&deployment).filter(Deployment::status.eq("waiting"));
        if restore_failed_during(&deployment).await? {
            let reason = Err(NOT_AFTER_FAILED_RESTORE.to_owned());
            finish(still_waiting, &mut deployment, reason, String::new()).await?;
            return Ok(None);
        }
        let queued = update!(still_waiting {
            status: "queued",
            runner: Some(runner()),
            heartbeat_at: laravel::now(),
        })
        .await?;
        if queued == 0 {
            return Ok(None);
        }
        if !backups::is_under_way(service_id).await? {
            return Ok(Some(deployment.id));
        }

        // The scheduler began a backup at the same moment, and that goes first...
        deployment.refresh().await?;
        update!(owned(&deployment) { status: "waiting" }).await?;
    }

    Ok(None)
}

async fn restore_failed_during(wait: &Deployment) -> laravel::Result<bool> {
    Deployment::query()
        .filter(Deployment::service_id.eq(wait.service_id))
        .filter(Deployment::action.eq("restore"))
        .filter(Deployment::status.eq("failed"))
        .filter(Deployment::finished_at.ge(wait.created_at))
        .exists()
        .await
}

/// Fails the operations whose hub process stopped before they finished, so they no longer
/// block the service. One another process still runs, such as the scheduler, is left alone. So is
/// a deploy that waits: nobody runs it yet, and `resume_waiting` starts it.
pub async fn recover() -> laravel::Result<()> {
    backups::recover().await?;
    let started = Deployment::query()
        .filter(Deployment::status.is_in(UNDER_WAY))
        .get()
        .await?;

    for deployment in started {
        if is_cut_off(&deployment) {
            give_up(deployment).await?;
        }
    }

    Ok(())
}

fn is_cut_off(deployment: &Deployment) -> bool {
    operations::is_cut_off(
        deployment.runner.as_deref(),
        deployment.heartbeat_at,
        deployment.updated_at,
    )
}

/// Fails a cut-off operation, unless it showed a sign of life, or started, after `deployment`
/// was read.
pub async fn give_up(mut deployment: Deployment) -> laravel::Result<bool> {
    let as_seen = owned(&deployment)
        .filter(Deployment::status.eq(deployment.status.as_str()))
        .filter(Deployment::heartbeat_at.eq(deployment.heartbeat_at));
    let log = deployment.log.take().unwrap_or_default();

    finish(as_seen, &mut deployment, Err(CUT_OFF.into()), log).await
}

/// How an operation ended.
#[derive(Debug, Clone, PartialEq, Eq)]
enum End {
    Succeeded,
    Failed(String),
    Cancelled(String),
}

impl End {
    fn status(&self) -> &'static str {
        match self {
            End::Succeeded => "succeeded",
            End::Failed(_) => "failed",
            End::Cancelled(_) => "cancelled",
        }
    }
}

impl From<Result<(), String>> for End {
    fn from(outcome: Result<(), String>) -> Self {
        match outcome {
            Ok(()) => End::Succeeded,
            Err(error) => End::Failed(error),
        }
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
        // The deploy that follows a restore decides...
        (Ok(()), "restore") => None,
        (Ok(()), _) => Some("stopped"),
    };

    record_end(unfinished, deployment, outcome.into(), log, service_status).await
}

/// Ends an operation that never touched the service, which goes on as it was.
async fn refuse(deployment: &mut Deployment, reason: String) -> laravel::Result<()> {
    record_end(owned(deployment), deployment, End::Failed(reason), String::new(), None).await?;

    Ok(())
}

async fn record_end(
    unfinished: Builder<Deployment>,
    deployment: &mut Deployment,
    end: End,
    mut log: String,
    service_status: Option<&str>,
) -> laravel::Result<bool> {
    if let End::Failed(reason) | End::Cancelled(reason) = &end {
        log.push_str(&format!("\n✗ {reason}\n"));
    }

    // Together: the next deploy may start the moment this one has ended, and its "deploying" must
    // not be overwritten with how this one left the service.
    let ended = db::transaction(async |_| {
        let ended = update!(unfinished {
            status: end.status(),
            log: Some(tail(&log)),
            finished_at: laravel::now(),
        })
        .await?;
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
            End::Failed(error) => operations::announce(kind, subject, &service.name, &Err(error)).await,
            End::Cancelled(_) => operations::announce_cancelled(kind, subject, &service.name).await,
        }
    }

    Ok(true)
}

/// How far an operation has come.
#[derive(Default)]
struct Progress {
    log: String,
    /// The titles of the steps that took away or started a container.
    changes: Vec<String>,
    /// Nothing asks any more whether a cancel came, so what fails now has failed.
    past_cancelling: bool,
    cancelled: bool,
    /// What a cancelled deploy that touched no container leaves.
    left: Option<Left>,
}

async fn run(mut deployment: Deployment, action: Action, hub: Hub) -> laravel::Result<()> {
    let mut service = Service::find_or_fail(deployment.service_id).await?;
    if matches!(action, Action::Remove { .. })
        && let Err(reason) = refuse_if_needed(&service).await
    {
        return refuse(&mut deployment, reason).await;
    }
    let restores = match deployment.restores_id {
        Some(id) => Some(Deployment::find_or_fail(id).await?),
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
    let status_before = service.status.clone();
    update!(service { status: "deploying" }).await?;

    let mut progress = Progress::default();
    let outcome = Box::pin(attempt(
        &mut service,
        action,
        &hub,
        &deployment,
        restores.as_ref(),
        &mut progress,
    ))
    .await;
    let outcome = match outcome {
        // It would have stopped after that step anyway, and whoever cancelled it expects no alarm...
        Err(error) if !progress.cancelled && !progress.past_cancelling && is_cancelled(&deployment).await => {
            Err(cancelled_by_failure(&deployment, &mut progress, &error).await?)
        }
        outcome => outcome,
    };
    let succeeded = outcome.is_ok();
    if restores.is_some() && !succeeded && progress.changes.is_empty() {
        progress
            .log
            .push_str("▸ The Compose file and variables stay as they were before the rollback\n");
    }
    let ended = if progress.cancelled {
        let status = match status_before.as_str() {
            _ if progress.left == Some(Left::Down) => "stopped",
            before if progress.changes.is_empty() && before != "deploying" => before,
            _ => "failed",
        };
        let end = End::Cancelled(outcome.err().unwrap_or_default());
        record_end(owned(&deployment), &mut deployment, end, progress.log, Some(status)).await?
    } else {
        let follow_up = match &outcome {
            Err(_) if action == Action::Deploy && !progress.changes.is_empty() => {
                Box::pin(prepare_rollback(&service, &deployment, &mut progress.log)).await?
            }
            _ => None,
        };
        let ended = end(&mut deployment, outcome, progress.log).await?;
        if let Some(rollback) = follow_up {
            if ended {
                return Box::pin(roll_back(&service, &deployment, rollback, hub)).await;
            }
            rollback.delete().await?;
        }
        ended
    };
    if !ended {
        tracing::warn!(
            deployment = deployment.id,
            succeeded,
            "An operation ended after it had been given up as cut off"
        );
        return Ok(());
    }

    if succeeded && matches!(action, Action::Remove { .. }) {
        let removed = service.clone();
        sso_wiring::removing(&removed).await?;
        outposts::delete_service(&hub, service).await?;
        // Another T3 Code takes over when that was the main one...
        agents::main_or_oldest().await?;
        authentik::forget_removed_later(&hub, &removed)?;
        proxy_logs::grafana_changed(&hub, &removed).await?;
        return Ok(());
    }
    service.refresh().await?;
    if succeeded && matches!(action, Action::Deploy) {
        Box::pin(follow_up(&hub, &service, &mut deployment)).await?;
    }

    Ok(())
}

/// What the rest of the hub does once a deploy worked, each with a line in the log.
async fn follow_up(hub: &Hub, service: &Service, deployment: &mut Deployment) -> laravel::Result<()> {
    match proxies::ensure_internal(hub, service).await {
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

/// Records the rollback that follows a deploy that failed over replaced containers, for a service
/// that asks for it. Before that deploy ends, so nobody finds the service free in between. A
/// rollback that fails is not followed by another.
async fn prepare_rollback(
    service: &Service,
    failed: &Deployment,
    log: &mut String,
) -> laravel::Result<Option<Deployment>> {
    // It may have been switched meanwhile, and one that was given up has lost the service...
    let wanted = Service::find(service.id)
        .await?
        .is_some_and(|service| service.auto_rollback);
    if !wanted || failed.restores_id.is_some() || keep(failed).await.is_err() {
        return Ok(None);
    }
    let last_good = match rollbacks::last_good(service, failed).await? {
        Ok(last_good) => last_good,
        Err(reason) => {
            log.push_str(&format!("! No automatic rollback. {reason}\n"));
            return Ok(None);
        }
    };

    let mut rollback = record_queued(service, Action::Deploy.name(), Trigger::Rollback).await?;
    update!(rollback {
        restores_id: Some(last_good.id)
    })
    .await?;
    log.push_str(
        "▸ Rolling back to the last good deployment. The Compose file and variables of this one stay with it: \
         \u{201c}Bring back its settings\u{201d} in its menu brings them back.\n",
    );

    Ok(Some(rollback))
}

/// Does the rollback that follows a failed deploy and tells of it. Not in the background, for the
/// same reason as `run_waiting`.
async fn roll_back(service: &Service, failed: &Deployment, rollback: Deployment, hub: Hub) -> laravel::Result<()> {
    let id = rollback.id;
    running(id, Action::Deploy, hub).await?;

    // One that didn't work has been told of like any other operation that failed...
    if Deployment::find(id)
        .await?
        .is_some_and(|rollback| rollback.status == "succeeded")
    {
        let why = operation_logs::reason(failed.log.as_deref()).unwrap_or_default();
        notifications::send(Message {
            kind: Kind::Deploys,
            status: "needs-attention",
            title: format!("{}: rolled back to the last good deployment", service.name),
            body: Some(format!(
                "The deploy failed after it had replaced containers: {why}\nIts Compose file and variables stay with \
                 that deployment, where \u{201c}Bring back its settings\u{201d} brings them back."
            )),
            path: Some(format!("/services/{}?tab=deployments", service.uuid)),
        })
        .await?;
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
) -> Result<(), String> {
    let mut rollback = None;
    match (action, restores) {
        (Action::Deploy, Some(to)) => {
            keep(deployment).await?;
            rollback = Some(Box::pin(Rollback::begin(service, to, deployment)).await?);
        }
        (Action::Deploy, None) => {
            keep(deployment).await?;
            Box::pin(bring_up_to_date(service, hub, &mut progress.log))
                .await
                .map_err(|e| e.to_string())?;
            if service.source().is_some() {
                stop_if_asked(deployment, progress, "the fetch from Git").await?;
                Box::pin(pull(service, hub, deployment, &mut progress.log)).await?;
            }
        }
        _ => {}
    }
    keep(deployment).await?;
    if action == Action::Deploy {
        remember(service, deployment).await?;
        stop_if_asked(deployment, progress, "the first step").await?;
    }
    let stack = match action {
        Action::Deploy => Some(stack_to_deploy(service).await?),
        _ => None,
    };
    guards::close_before(hub, service, action, stack.as_ref()).await?;

    let plan = Box::pin(plan(
        service,
        action,
        stack,
        hub,
        deployment,
        rollback.as_ref(),
        progress,
    ))
    .await?;
    Box::pin(execute(
        service,
        action,
        plan,
        hub,
        deployment,
        rollback.as_ref(),
        progress,
    ))
    .await?;
    if matches!(action, Action::Remove { .. }) {
        // Last, so a removal that fails leaves a service that still has its domains...
        proxies::detach(hub, service).await.map_err(|e| e.to_string())?;
    }

    Ok(())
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

/// Makes a deploy whose step failed after it was cancelled a cancelled one, and answers with what
/// it says of itself.
async fn cancelled_by_failure(
    deployment: &Deployment,
    progress: &mut Progress,
    error: &str,
) -> laravel::Result<String> {
    progress.cancelled = true;
    let left = if progress.changes.is_empty() {
        let left = left_by_the_last(deployment).await?;
        progress.left = Some(left);
        left.words()
    } else {
        "Some containers were already replaced, so check what runs."
    };

    Ok(format!("Cancelled. {left} The step that still ran failed: {error}"))
}

/// Asked between two steps of a deploy: an error, and `cancelled` set, once someone wants it
/// stopped.
async fn stop_if_asked(deployment: &Deployment, progress: &mut Progress, next: &str) -> Result<(), String> {
    if !is_cancelled(deployment).await {
        return Ok(());
    }

    progress.cancelled = true;
    let started: Vec<&str> = progress
        .changes
        .iter()
        .filter_map(|title| title.strip_prefix("Start "))
        .collect();
    let left = if started.is_empty() {
        let left = left_by_the_last(deployment).await.map_err(|e| e.to_string())?;
        progress.left = Some(left);
        left.words().to_owned()
    } else if deployment.restores_id.is_some() {
        format!(
            "Already on the older version: {}. The rest is as it was. The saved Compose file and variables are the older ones.",
            started.join(", ")
        )
    } else {
        format!(
            "Already on the new version: {}. The rest is as it was.",
            started.join(", ")
        )
    };
    Err(format!("Cancelled before {next}. {left}"))
}

/// Keeps what is about to be deployed on the deployment's row, for a rollback.
async fn remember(service: &Service, deployment: &Deployment) -> Result<(), String> {
    update!(owned(deployment) {
        compose: Some(service.compose.clone()),
        env: service.env.clone(),
        commit: service.commit.clone(),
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
    let in_force = git::in_force(service, &source.path, &snapshot.compose)
        .await
        .map_err(|e| e.to_string())?;
    if in_force.overridden {
        log.push_str(&format!(
            "▸ Your version of {} is used, not the repository's\n",
            source.path
        ));
    }
    if in_force.changed {
        log.push_str(&changed_since(&source.path));
    }

    keep(deployment).await?;
    update!(service {
        compose: in_force.compose,
        repository_compose: Some(snapshot.compose),
        commit: Some(snapshot.commit),
    })
    .await
    .map_err(|e| e.to_string())?;
    for name in databases::adopt_detected(service).await.map_err(|e| e.to_string())? {
        log.push_str(&format!("  {name} runs a database: now managed, so backups dump it\n"));
    }

    Ok(())
}

fn changed_since(path: &str) -> String {
    format!("! The repository's {path} changed since you overrode it\n")
}

/// Copies the repository, at the commit just fetched, to the machine that builds the images.
/// The hub downloads it with its token and hands the server only the files.
async fn upload_source(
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
    for file in own {
        log.push_str(&format!("▸ Use your version of {}\n", file.path));
        if file.is_outdated(replaced.get(Path::new(&file.path)).map(Vec::as_slice)) {
            log.push_str(&changed_since(&file.path));
        }
    }

    Ok(overlaid)
}

fn short(commit: &str) -> &str {
    commit.get(..12).unwrap_or(commit)
}

/// What a deploy starts, ports bound to the machine's own address. Everything that decides about
/// a deploy has to look at this one: it knows the variables of the project's databases.
async fn stack_to_deploy(service: &Service) -> Result<Stack, String> {
    let links = databases::links(service).await.map_err(|e| e.to_string())?;
    let mut stack = links.stack(service).map_err(|e| e.to_string())?;
    stack.check_environments().map_err(|e| e.to_string())?;
    if let Some(address) = proxies::upstream(service).await.map_err(|e| e.to_string())? {
        stack.bind_ports_to(address);
    }

    Ok(stack)
}

/// What an operation is about to do on the service's machine.
struct Plan {
    containers: Containers,
    /// The service's containers as they were.
    before: Vec<Container>,
    steps: Vec<Step>,
    /// What a deploy starts.
    stack: Option<Stack>,
}

/// Decides the steps of an operation. No container of the service is touched yet.
async fn plan(
    service: &Service,
    action: Action,
    stack: Option<Stack>,
    hub: &Hub,
    deployment: &Deployment,
    rollback: Option<&Rollback<'_>>,
    progress: &mut Progress,
) -> Result<Plan, String> {
    let containers = containers(service, hub).await.map_err(|e| e.to_string())?;
    let before = containers
        .stack_containers(&service.app_name)
        .await
        .map_err(|e| e.to_string())?;
    let existing: Vec<String> = before.iter().map(|c| c.name.clone()).collect();

    let mut deployed = None;
    let steps = match action {
        Action::Deploy => {
            let mut stack = stack.ok_or("There is nothing to deploy.")?;
            fit_to_machine(&mut stack, service, &containers, &mut progress.log).await?;
            if let Some(rollback) = rollback {
                rollback.pin(&mut stack)?;
            }
            if stack.builds() {
                stop_if_asked(deployment, progress, "the download of the source").await?;
                upload_source(service, &containers, &mut stack, hub, deployment, &mut progress.log).await?;
            }
            let steps = stack.deploy_steps(&existing);
            deployed = Some(stack);
            steps
        }
        Action::Stop => compose::stop_steps(&existing),
        Action::Remove { volumes } => {
            let owned = if volumes { owned_volumes(service) } else { Vec::new() };
            compose::remove_steps(&service.app_name, &existing, &owned)
        }
    };

    Ok(Plan {
        containers,
        before,
        steps,
        stack: deployed,
    })
}

/// The volumes a removal takes along. None when the Compose file can't be read.
fn owned_volumes(service: &Service) -> Vec<String> {
    let Ok(stack) = service.stack() else {
        return Vec::new();
    };

    stack
        .volumes
        .into_iter()
        .filter(|volume| volume.kind == VolumeKind::Named)
        .map(|volume| volume.source)
        .collect()
}

async fn execute(
    service: &Service,
    action: Action,
    plan: Plan,
    hub: &Hub,
    deployment: &Deployment,
    rollback: Option<&Rollback<'_>>,
    progress: &mut Progress,
) -> Result<(), String> {
    let containers = &plan.containers;

    keep(deployment).await?;
    let last_question = plan.steps.iter().rposition(|step| !step.finishes);
    for (place, step) in plan.steps.into_iter().enumerate() {
        if action == Action::Deploy && !step.finishes {
            stop_if_asked(deployment, progress, &format!("\u{201c}{}\u{201d}", step.title)).await?;
        }
        progress.past_cancelling = last_question.is_none_or(|last| place >= last);
        if step.replaces && progress.changes.is_empty() {
            if let Some(rollback) = rollback {
                Box::pin(rollback.save(service, &mut progress.log)).await?;
            }
            update!(owned(deployment) { changed: Some(true) })
                .await
                .map_err(|e| e.to_string())?;
        }
        progress.log.push_str(&format!("▸ {}\n", step.title));
        // A wait can take minutes; show what it is waiting for while it does.
        if step.wait.is_some() {
            save_log(deployment, &progress.log).await?;
        }
        if step.replaces {
            progress.changes.push(step.title.clone());
        }
        run_step(containers, &step, &mut progress.log).await?;
        save_log(deployment, &progress.log).await?;
    }
    if let Some(stack) = plan.stack {
        progress.past_cancelling = true;
        let log = &mut progress.log;
        log.push_str("▸ Check that the containers stay up\n");
        save_log(deployment, log).await?;
        watch(containers, &stack, hub, log).await?;
        let services: Vec<String> = stack.services.into_iter().map(|service| service.name).collect();
        match containers.stack_containers(&service.app_name).await {
            Ok(after) => {
                if let Some(images) = rollbacks::ran(&services, &after, log) {
                    update!(owned(deployment) { images: Some(Json(images)) })
                        .await
                        .map_err(|e| e.to_string())?;
                }
                Box::pin(rollbacks::tidy(containers, service, &plan.before, &after, log)).await;
            }
            Err(error) => log.push_str(&format!(
                "! Could not read back what runs now, so old images stay and this deployment can't be returned to later: {error}\n"
            )),
        }
        save_log(deployment, log).await?;
    }

    Ok(())
}

/// Fails a deploy whose containers don't stay up. Not one whose containers can't be looked at any
/// more: every step of it worked.
async fn watch(containers: &Containers, stack: &Stack, hub: &Hub, log: &mut String) -> Result<(), String> {
    let needs = Duration::from_secs(hub.deploy_watch_seconds.into());
    let fallen = match containers.stay_up(stack, needs).await {
        Ok(None) => return Ok(()),
        Ok(Some(fallen)) => fallen,
        Err(error) => {
            log.push_str(&format!("! Could not see whether they do: {error}\n"));
            return Ok(());
        }
    };
    if let Ok(output) = containers.logs(&fallen.container, LAST_LINES).await
        && !output.trim().is_empty()
    {
        log.push_str(&format!("  The last lines of {}:\n", fallen.container));
        push_output(log, &output);
    }

    Err(format!("{} doesn't stay up: it {}.", fallen.service, fallen.reason))
}

/// Adds what depends on the machine the stack goes to, and tells what the owner should know.
async fn fit_to_machine(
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

fn push_output(log: &mut String, output: &str) {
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
