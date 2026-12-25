//! Deploys, stops and removals of a service. Each one is a `Deployment` row whose log grows
//! step by step while the work runs in the background, so the page can follow it.
//!
//! Background work, not a queued job: the hub runs no queue worker. A deploy cut short by a hub
//! restart is marked failed the next time anyone looks, and is simply deployed again.

use std::collections::HashSet;

use hub_ops::compose::{self, Step};
use hub_ops::containers::replaced_images;
use hub_ops::{Container, Containers, ImageRemoval, Stack, VolumeKind};
use laravel::db::Builder;
use laravel::model::{create, update};
use laravel::task;

use crate::config::hub::Hub;
use crate::events::OperationKind;
use crate::models::{Deployment, GitProvider, Server, Service};
pub use crate::support::operations::runner;
use crate::support::operations::{self, BEAT, CUT_OFF};
use crate::support::{agents, authentik, catalog, databases, forgejo, guards, proxies, proxy_logs};

const MAX_LOG: usize = 256 * 1024;

/// Not finished: waiting behind another operation, about to start, or under way.
const ACTIVE: [&str; 3] = ["waiting", "queued", "running"];

/// Held while a waiting deploy is recorded or started, so an operation that finishes at that
/// moment can't miss it.
static HANDOVER: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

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
    fn name(self) -> &'static str {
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

pub async fn busy(service: &Service) -> laravel::Result<bool> {
    recover().await?;

    Deployment::query()
        .filter(Deployment::service_id.eq(service.id))
        .filter(Deployment::status.is_in(ACTIVE))
        .exists()
        .await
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

/// Deploys after a push: now, or right after the operation that is running. One waiting deploy is enough for
/// any number of pushes: it reads the branch head when it starts.
pub async fn start_or_wait(service: &Service, hub: Hub) -> laravel::Result<Deployment> {
    let _handover = HANDOVER.lock().await;
    if !busy(service).await? {
        return start_by(Trigger::Push, service, Action::Deploy, hub).await;
    }

    let waiting = Deployment::query()
        .filter(Deployment::service_id.eq(service.id))
        .filter(Deployment::status.eq("waiting"))
        .first()
        .await?;
    match waiting {
        Some(deployment) => Ok(deployment),
        None => {
            create!(Deployment {
                service: service,
                action: Action::Deploy.name(),
                trigger: Trigger::Push.name(),
                status: "waiting",
                runner: runner(),
                heartbeat_at: laravel::now(),
            })
            .await
        }
    }
}

/// Records the operation someone asked for and starts it without waiting for it.
pub async fn start(service: &Service, action: Action, hub: Hub) -> laravel::Result<Deployment> {
    start_by(Trigger::Manual, service, action, hub).await
}

pub async fn start_by(trigger: Trigger, service: &Service, action: Action, hub: Hub) -> laravel::Result<Deployment> {
    let deployment = record(service, action, trigger).await?;
    task::background(running(deployment.id, action, hub))?;

    Ok(deployment)
}

/// Records an operation that `running` is about to do. The service is busy from here on.
pub(crate) async fn record(service: &Service, action: Action, trigger: Trigger) -> laravel::Result<Deployment> {
    create!(Deployment {
        service: service,
        action: action.name(),
        trigger: trigger.name(),
        status: "queued",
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
        start_waiting(id, hub).await?;
        outcome
    })
}

/// The operation's row for as long as its runner has not finished it. Everything a running
/// operation writes to it goes through here.
fn owned(deployment: &Deployment) -> Builder<Deployment> {
    Deployment::query()
        .filter(Deployment::id.eq(deployment.id))
        .filter(Deployment::runner.eq(deployment.runner.clone()))
        .filter(Deployment::status.is_in(ACTIVE))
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

/// Says the operation still runs, and the same for the deploy waiting behind it, which nobody
/// runs yet.
pub(crate) async fn beat(deployment: &Deployment) -> laravel::Result<()> {
    if !owned(deployment).exists().await? {
        return Ok(());
    }
    update!(owned(deployment) {
        heartbeat_at: laravel::now()
    })
    .await?;
    let waiting = Deployment::query()
        .filter(Deployment::service_id.eq(deployment.service_id))
        .filter(Deployment::status.eq("waiting"));
    update!(waiting {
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

/// Starts the deploy that waited behind the operation `finished`, if there is one. When that was
/// given up and another one runs by now, the deploy goes on waiting for that.
async fn start_waiting(finished: u64, hub: Hub) -> laravel::Result<()> {
    let _handover = HANDOVER.lock().await;
    let Some(finished) = Deployment::find(finished).await? else {
        return Ok(());
    };
    let another_runs = Deployment::query()
        .filter(Deployment::service_id.eq(finished.service_id))
        .filter(Deployment::id.ne(finished.id))
        .filter(Deployment::status.is_in(["queued", "running"]))
        .exists()
        .await?;
    if another_runs {
        return Ok(());
    }
    let waiting = Deployment::query()
        .filter(Deployment::service_id.eq(finished.service_id))
        .filter(Deployment::status.eq("waiting"))
        .first()
        .await?;
    if let Some(deployment) = waiting {
        let still_waiting = owned(&deployment).filter(Deployment::status.eq("waiting"));
        let queued = update!(still_waiting {
            status: "queued",
            runner: Some(runner()),
            heartbeat_at: laravel::now(),
        })
        .await?;
        if queued == 1 {
            task::background(running(deployment.id, Action::Deploy, hub))?;
        }
    }

    Ok(())
}

/// Fails the deploy that waited behind an operation it must not follow.
pub(crate) async fn refuse_waiting(service_id: u64, reason: &str) -> laravel::Result<()> {
    let _handover = HANDOVER.lock().await;
    let waiting = Deployment::query()
        .filter(Deployment::service_id.eq(service_id))
        .filter(Deployment::status.eq("waiting"))
        .get()
        .await?;
    for mut deployment in waiting {
        finish(
            owned(&deployment),
            &mut deployment,
            Err(reason.to_owned()),
            String::new(),
        )
        .await?;
    }

    Ok(())
}

/// Fails the operations whose hub process stopped before they finished, so they no longer
/// block the service. One another process still runs, such as the scheduler, is left alone, and
/// so is a deploy waiting behind an operation that is still going.
pub async fn recover() -> laravel::Result<()> {
    let active = Deployment::query()
        .filter(Deployment::status.is_in(ACTIVE))
        .get()
        .await?;

    let (waiting, started): (Vec<_>, Vec<_>) = active.into_iter().partition(|d| d.status == "waiting");
    let mut going = HashSet::new();
    for deployment in started.into_iter().chain(waiting) {
        if deployment.status == "waiting" && going.contains(&deployment.service_id) {
            continue;
        }
        let service_id = deployment.service_id;
        if !is_cut_off(&deployment) || !give_up(deployment).await? {
            going.insert(service_id);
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
        bring_up_to_date(service, hub, log).await.map_err(|e| e.to_string())?;
    }
    pull(service, action, log).await?;
    keep(deployment).await?;
    guards::close_before(hub, service, action).await?;

    execute(service, action, hub, deployment, log).await?;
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
async fn pull(service: &mut Service, action: Action, log: &mut String) -> Result<(), String> {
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
    log: &mut String,
) -> Result<(), String> {
    let (Some(source), Some(commit)) = (service.source(), service.commit.as_deref()) else {
        return Err("Building images needs the service to deploy from a Git repository.".into());
    };
    let provider = provider(service).await?;

    let compose_dir = source.path.rsplit_once('/').map_or("", |(dir, _)| dir);
    let workdir = hub.data_dir().join("builds").join(&service.app_name);
    tokio::fs::create_dir_all(&workdir).await.map_err(|e| e.to_string())?;
    let archive = workdir.join("source.tar.gz");

    log.push_str(&format!("▸ Download {} at {}\n", source.repository, short(commit)));
    let built = match provider.api().archive(&source, commit, &archive).await {
        Ok(size) => {
            log.push_str(&format!(
                "  {:.1} MB\n▸ Copy it to the build machine\n",
                size as f64 / 1e6
            ));
            containers
                .prepare_builds(stack, compose_dir, &archive)
                .await
                .map_err(|e| e.to_string())
        }
        Err(error) => Err(error.to_string()),
    };
    let _ = tokio::fs::remove_dir_all(&workdir).await;
    log.push_str(&built?);

    Ok(())
}

fn short(commit: &str) -> &str {
    commit.get(..12).unwrap_or(commit)
}

async fn execute(
    service: &Service,
    action: Action,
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
            let links = databases::links(service).await.map_err(|e| e.to_string())?;
            let mut stack = links.stack(service).map_err(|e| e.to_string())?;
            stack.runtime = containers.runtime();
            stack.extra_hosts = proxies::internal_hosts()
                .await
                .map_err(|e| e.to_string())?
                .into_iter()
                .map(|(address, name)| (name, address.to_string()))
                .collect();
            match proxies::upstream(service).await.map_err(|e| e.to_string())? {
                Some(address) => stack.bind_ports_to(address),
                None if stack.services.iter().any(|s| !s.ports.is_empty()) => log.push_str(
                    "! This machine isn't in the WireGuard network, so its ports listen on every interface.\n",
                ),
                None => {}
            }
            for warning in &stack.warnings {
                log.push_str(&format!("! {warning}\n"));
            }
            if stack.builds() {
                upload_source(service, &containers, &mut stack, hub, log).await?;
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
