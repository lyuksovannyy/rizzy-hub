//! Deploys, stops and removals of a service. Each one is a `Deployment` row whose log grows
//! step by step while the work runs in the background, so the page can follow it.
//!
//! Background work, not a queued job: the hub runs no queue worker. A deploy cut short by a hub
//! restart is marked failed the next time anyone looks, and is simply deployed again. One that
//! still waited then is not lost: `resume_waiting` starts it.

use hub_ops::compose::{self, Step};
use hub_ops::containers::replaced_images;
use hub_ops::{Container, Containers, ImageRemoval, Stack, VolumeKind};
use laravel::db::Builder;
use laravel::model::{create, update};
use laravel::task;
use laravel::time::Timestamp;

use crate::config::hub::Hub;
use crate::events::OperationKind;
use crate::models::{Deployment, GitProvider, Server, Service};
pub use crate::support::operations::runner;
use crate::support::operations::{self, BEAT, CUT_OFF};
use crate::support::{agents, authentik, backups, catalog, databases, forgejo, guards, proxies, proxy_logs};

const MAX_LOG: usize = 256 * 1024;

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
}

impl Trigger {
    pub fn name(self) -> &'static str {
        match self {
            Trigger::Manual => "manual",
            Trigger::Push => "push",
            Trigger::Hub => "hub",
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
    })
    .await
}

/// `run`, boxed: a deploy can start others (Authentik's linked apps), and the box keeps the
/// compiler from chasing that loop.
pub fn running(
    id: u64,
    action: Action,
    hub: Hub,
) -> std::pin::Pin<Box<dyn Future<Output = laravel::Result<()>> + Send>> {
    Box::pin(async move {
        let deployment = Deployment::find_or_fail(id).await?;
        let (seen, runner) = (deployment.clone(), deployment.runner.clone());
        let work = run(deployment, action, hub.clone());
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
    let begun = update!(queued { status: "running" }).await? == 1;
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

    record_end(unfinished, deployment, outcome, log, service_status).await
}

/// Ends an operation that never touched the service, which goes on as it was.
async fn refuse(deployment: &mut Deployment, reason: String) -> laravel::Result<()> {
    record_end(owned(deployment), deployment, Err(reason), String::new(), None).await?;

    Ok(())
}

async fn record_end(
    unfinished: Builder<Deployment>,
    deployment: &mut Deployment,
    outcome: Result<(), String>,
    mut log: String,
    service_status: Option<&str>,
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
    deployment.refresh().await?;

    if let Some(mut service) = Service::find(deployment.service_id).await? {
        if let Some(status) = service_status {
            update!(service { status }).await?;
        }
        let kind = match deployment.action.as_str() {
            "stop" => OperationKind::Stop,
            "remove" => OperationKind::Remove,
            "restore" => OperationKind::Restore,
            _ => OperationKind::Deploy,
        };
        operations::announce(kind, Some(service.uuid), &service.name, &outcome.map(|()| Vec::new())).await;
    }

    Ok(true)
}

async fn run(mut deployment: Deployment, action: Action, hub: Hub) -> laravel::Result<()> {
    let mut service = Service::find_or_fail(deployment.service_id).await?;
    if matches!(action, Action::Remove { .. })
        && let Err(reason) = refuse_if_needed(&service).await
    {
        return refuse(&mut deployment, reason).await;
    }
    if !begin(&deployment).await? {
        return Ok(());
    }
    update!(service { status: "deploying" }).await?;

    let mut log = String::new();
    let outcome = attempt(&mut service, action, &hub, &deployment, &mut log).await;
    let succeeded = outcome.is_ok();
    if !end(&mut deployment, outcome, log).await? {
        tracing::warn!(
            deployment = deployment.id,
            succeeded,
            "An operation ended after it had been given up as cut off"
        );
        return Ok(());
    }

    if succeeded && matches!(action, Action::Remove { .. }) {
        let removed = service.clone();
        service.delete().await?;
        // Another T3 Code takes over when that was the main one...
        agents::main_or_oldest().await?;
        authentik::forget_removed_later(&hub, &removed)?;
        proxy_logs::grafana_changed(&hub, &removed).await?;
        return Ok(());
    }
    service.refresh().await?;
    if succeeded && matches!(action, Action::Deploy) {
        match proxies::ensure_internal(&hub, &service).await {
            Ok(Some(report)) => append_log(&mut deployment, &report).await?,
            Ok(None) => {}
            Err(error) => append_log(&mut deployment, &format!("! WireGuard name: {error}")).await?,
        }
        match agents::deployed(&hub, &service).await {
            Ok(Some(report)) => append_log(&mut deployment, &report).await?,
            Ok(None) => {}
            Err(error) => append_log(&mut deployment, &format!("! T3 Code: {error}")).await?,
        }
        // Before the sign-in through Authentik, which could take the admin's name first...
        match forgejo::deployed(&hub, &service).await {
            Ok(Some(report)) => append_log(&mut deployment, &report).await?,
            Ok(None) => {}
            Err(error) => append_log(&mut deployment, &format!("! Forgejo admin: {error}")).await?,
        }
        match authentik::deployed(&hub, &service).await {
            Ok(Some(report)) => append_log(&mut deployment, &report).await?,
            Ok(None) => {}
            Err(error) => append_log(&mut deployment, &format!("! Authentik: {error}")).await?,
        }
        match proxy_logs::grafana_changed(&hub, &service).await {
            Ok(Some(report)) => append_log(&mut deployment, &report).await?,
            Ok(None) => {}
            Err(error) => append_log(&mut deployment, &format!("! Proxy logs: {error}")).await?,
        }
    }

    Ok(())
}

async fn attempt(
    service: &mut Service,
    action: Action,
    hub: &Hub,
    deployment: &Deployment,
    log: &mut String,
) -> Result<(), String> {
    if action == Action::Deploy {
        keep(deployment).await?;
        bring_up_to_date(service, hub, log).await.map_err(|e| e.to_string())?;
    }
    pull(service, action, deployment, log).await?;
    keep(deployment).await?;
    let stack = match action {
        Action::Deploy => Some(stack_to_deploy(service).await?),
        _ => None,
    };
    guards::close_before(hub, service, action, stack.as_ref()).await?;

    execute(service, action, stack, hub, deployment, log).await?;
    if matches!(action, Action::Remove { .. }) {
        // Last, so a removal that fails leaves a service that still has its domains...
        proxies::detach(hub, service).await.map_err(|e| e.to_string())?;
    }

    Ok(())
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
    agents::keep_current(service).await?;
    let changes = [
        catalog::keep_current(service).await?,
        authentik::keep_current(hub, service).await?,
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
async fn pull(service: &mut Service, action: Action, deployment: &Deployment, log: &mut String) -> Result<(), String> {
    let (Action::Deploy, Some(source)) = (action, service.source()) else {
        return Ok(());
    };
    let provider = provider(service).await?;

    log.push_str(&format!(
        "▸ Fetch {} from {} ({})\n",
        source.path, source.repository, source.branch
    ));
    let snapshot = provider.api().snapshot(&source).await.map_err(|e| e.to_string())?;
    log.push_str(&format!("  commit {}\n", short(&snapshot.commit)));

    keep(deployment).await?;
    update!(service {
        compose: snapshot.compose,
        commit: Some(snapshot.commit),
    })
    .await
    .map_err(|e| e.to_string())?;
    for name in databases::adopt_detected(service).await.map_err(|e| e.to_string())? {
        log.push_str(&format!("  {name} runs a database: now managed, so backups dump it\n"));
    }

    Ok(())
}

async fn provider(service: &Service) -> Result<GitProvider, String> {
    let provider = match service.git_provider_id {
        Some(id) => GitProvider::find(id).await.map_err(|e| e.to_string())?,
        None => None,
    };

    provider.ok_or_else(|| "The Git account this service deploys from is gone. Reconnect it.".into())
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
    let provider = provider(service).await?;

    let compose_dir = source.path.rsplit_once('/').map_or("", |(dir, _)| dir);
    // A name of its own: a deploy that was given up may still write to and remove its folder...
    let workdir = hub
        .data_dir()
        .join("builds")
        .join(format!("{}-{}", service.app_name, deployment.id));
    tokio::fs::create_dir_all(&workdir).await.map_err(|e| e.to_string())?;
    let archive = workdir.join("source.tar.gz");

    log.push_str(&format!("▸ Download {} at {}\n", source.repository, short(commit)));
    let built = async {
        let size = provider
            .api()
            .archive(&source, commit, &archive)
            .await
            .map_err(|e| e.to_string())?;
        log.push_str(&format!(
            "  {:.1} MB\n▸ Copy it to the build machine\n",
            size as f64 / 1e6
        ));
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

async fn execute(
    service: &Service,
    action: Action,
    stack: Option<Stack>,
    hub: &Hub,
    deployment: &Deployment,
    log: &mut String,
) -> Result<(), String> {
    let containers = containers(service, hub).await.map_err(|e| e.to_string())?;
    let before = containers
        .stack_containers(&service.app_name)
        .await
        .map_err(|e| e.to_string())?;
    let existing: Vec<String> = before.iter().map(|c| c.name.clone()).collect();

    let steps = match action {
        Action::Deploy => {
            let mut stack = stack.ok_or("There is nothing to deploy.")?;
            stack.runtime = containers.runtime();
            stack.extra_hosts = proxies::internal_hosts()
                .await
                .map_err(|e| e.to_string())?
                .into_iter()
                .map(|(address, name)| (name, address.to_string()))
                .collect();
            let on_the_network = proxies::upstream(service).await.map_err(|e| e.to_string())?.is_some();
            if !on_the_network && stack.services.iter().any(|s| !s.ports.is_empty()) {
                log.push_str(
                    "! This machine isn't in the WireGuard network, so its ports listen on every interface.\n",
                );
            }
            for warning in &stack.warnings {
                log.push_str(&format!("! {warning}\n"));
            }
            if stack.builds() {
                upload_source(service, &containers, &mut stack, hub, deployment, log).await?;
            }
            stack.deploy_steps(&existing)
        }
        Action::Stop => compose::stop_steps(&existing),
        Action::Remove { volumes } => {
            let owned: Vec<String> = match service.stack() {
                Ok(stack) if volumes => stack
                    .volumes
                    .into_iter()
                    .filter(|v| v.kind == VolumeKind::Named)
                    .map(|v| v.source)
                    .collect(),
                _ => Vec::new(),
            };
            compose::remove_steps(&service.app_name, &existing, &owned)
        }
    };

    keep(deployment).await?;
    for step in steps {
        log.push_str(&format!("▸ {}\n", step.title));
        // A wait can take minutes; show what it is waiting for while it does.
        if step.wait.is_some() {
            save_log(deployment, log).await?;
        }
        run_step(&containers, &step, log).await?;
        save_log(deployment, log).await?;
    }
    if action == Action::Deploy {
        remove_replaced_images(&containers, service, &before, log).await;
        save_log(deployment, log).await?;
    }

    Ok(())
}

/// Removes the images this deploy moved the service off, so pulls and rebuilds don't fill the
/// disk with untagged ones. Only those, never a prune: anything else on the machine is the
/// owner's. Whatever goes wrong here is logged and leaves the deploy succeeded.
async fn remove_replaced_images(containers: &Containers, service: &Service, before: &[Container], log: &mut String) {
    let after = match containers.stack_containers(&service.app_name).await {
        Ok(after) => after,
        Err(error) => {
            log.push_str(&format!("! Old images not removed: {error}\n"));
            return;
        }
    };

    for id in replaced_images(before, &after) {
        let short = short(&id);
        match containers.remove_image(&id).await {
            Ok(ImageRemoval::Removed) => log.push_str(&format!("▸ Removed the replaced image {short}\n")),
            Ok(ImageRemoval::Missing) => {}
            Ok(ImageRemoval::Kept(_)) => log.push_str(&format!("▸ Kept the replaced image {short}: still in use\n")),
            Err(error) => log.push_str(&format!("! Replaced image {short} not removed: {error}\n")),
        }
    }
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
