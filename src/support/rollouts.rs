//! The safe redeploy, as far as the database goes: `hub_ops::rollout` plans which container
//! replaces which, and this module runs it and writes down how far it came. New containers are made
//! beside the old ones; the old ones go only after every new one is proven. Until then any
//! failure or cancel takes the new ones away and puts the old ones back.
//!
//! `Deployment.held` has everything another process needs to finish that, or to undo it: `undo` and
//! `settle` read it from the row, and only from there.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use hub_ops::compose::{Step, is_image_id};
use hub_ops::containers::Action as ContainerAction;
use hub_ops::rollout::{self, Existing, Known, MountKind, NEXT, Placed, Placement, Rollout, Turn, is_on_trial};
use hub_ops::standstill::Standstill;
use hub_ops::steady::{Fallen, Returned, Started};
use hub_ops::{Container, Containers, OpsError, Stack, StackService, Until, Wait};
use laravel::db::Json;
use laravel::model::update;
use laravel::task;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use tokio::time::Instant;

use crate::config::hub::Hub;
use crate::models::{Deployment, Server, Service};
use crate::support::deploys::{self, End, Ending, Failure, Progress, Trigger};
use crate::support::rollbacks::{self, Rollback};
use crate::support::{image_updates, machines, operations};

/// How often a removal, a renaming or a start on the way out is tried before it counts as refused.
const TRIES: u32 = 3;
const BETWEEN_TRIES: Duration = Duration::from_secs(1);
/// How often a deploy that only waits asks whether somebody wants it stopped.
const ASKED_AGAIN: Duration = Duration::from_secs(2);

const DEPLOY_AGAIN: &str = "Deploy it again.";
const BACK_AGAIN: &str = "The version before it runs again.";
const NEVER_STOPPED: &str = "The version before it never stopped.";

pub(crate) const UNTOUCHED: &str = "No container was touched.";
pub(crate) const STILL_RUNS: &str = "No container was touched: what ran before still runs.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    /// New containers are made, and none is started. The old ones go on as if nothing happened.
    Prepare,
    /// Old containers may be stopped and new ones run in their place.
    Switch,
    /// The new ones are good. There is only the way forward from here.
    Commit,
}

/// What another process needs to finish or undo a deploy, on its row from the first new container
/// until the end.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Held {
    pub phase: Phase,
    /// What the service goes back to when the deploy is undone.
    pub status: String,
    /// Why it is being undone, once that is known.
    #[serde(default)]
    pub reason: Option<String>,
    /// Somebody stopped it, so its end is no failure.
    #[serde(default)]
    pub cancelled: bool,
    /// The owner heard that its machine is silent.
    #[serde(default)]
    pub told: bool,
    /// Since when the way out can't go on, because the machine is silent or refuses.
    #[serde(default)]
    pub since: Option<Timestamp>,
    /// What the engine said, when the machine answers and refuses. `None` while it is silent.
    #[serde(default)]
    pub refusal: Option<String>,
    /// A new container that shares a port or data with an old one starts with the machine as soon as
    /// it is made: this engine can't change a restart policy afterwards.
    #[serde(default)]
    pub armed: bool,
    /// The containers that stop for a new one, as they were, in the order they come back.
    #[serde(default)]
    pub old: Vec<Old>,
    #[serde(default)]
    pub new: Vec<New>,
    /// Containers of services the file no longer lists.
    #[serde(default)]
    pub remove: Vec<String>,
    /// What the commit saves on the service.
    #[serde(default)]
    pub save: Option<Save>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Old {
    pub name: String,
    pub id: String,
    pub running: bool,
    /// It ran at that moment, and not only between two crashes. What it does once it is back is only
    /// judged then.
    #[serde(default)]
    pub up: bool,
    #[serde(default)]
    pub paused: bool,
    pub restart: String,
    /// It is down, and not done, when it ends with code 0.
    #[serde(default)]
    pub stays: bool,
    /// A job that may have ended by itself: its turn to stop hasn't come.
    #[serde(default)]
    pub untouched: bool,
    /// A job that an undo started again. However it ends, nobody starts it once more.
    #[serde(default)]
    pub rerun: bool,
    /// When this deploy had stopped it, if it ran until then. An undo moves it on by the time in which
    /// the new one answered.
    #[serde(default)]
    pub stopped_at: Option<Timestamp>,
    /// Since when the new container of its service may have answered in its place.
    #[serde(default)]
    pub answered_at: Option<Timestamp>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct New {
    pub service: String,
    pub name: String,
    pub id: String,
    /// It has to run, and is no job that may have ended by now.
    #[serde(default)]
    pub stays: bool,
    /// A health check proves it. The engine may check others too, as a job made from an app's image,
    /// and what that says means nothing. `None` on rows from before the hub noted it.
    #[serde(default)]
    pub checked: Option<bool>,
    /// It does its work once, so nobody starts it a second time.
    #[serde(default)]
    pub is_job: bool,
    /// An old container of its service was in nobody's way when the switch began.
    #[serde(default)]
    pub beside: bool,
    /// How often its engine had started it again when it was proven.
    #[serde(default)]
    pub restarts: i64,
}

impl New {
    /// Whether it failed since its proof, though it may run at this moment. The count begins anew when
    /// somebody starts it.
    fn failed_since(&self, now: &Existing) -> bool {
        now.restarts > 0 && now.restarts != self.restarts
    }

    /// Whether it runs, and is not unwell, or is through with its work.
    fn is_good(&self, now: &Existing) -> bool {
        // One that a machine's restart ended has no end of its own.
        let is_through = !self.stays && (now.ended_well || self.runs_once(now) && now.fresh);

        !now.paused && !self.is_unwell(now) && (now.up && !self.failed_since(now) || is_through)
    }

    fn runs_once(&self, now: &Existing) -> bool {
        self.is_job || !self.stays && now.restart == "no"
    }

    fn is_unwell(&self, now: &Existing) -> bool {
        let is_checked = self.checked.unwrap_or(self.stays && now.check.is_some());

        is_checked && now.up && now.unhealthy
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Save {
    /// The settings the rollback went back to, which stand on the deployment's own row.
    Rollback {
        /// `rollbacks::fingerprint` of what the service had saved when it began.
        replaces: String,
    },
    /// The versions an automatic update moved to.
    Versions { changes: Vec<VersionChange> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionChange {
    pub service: String,
    /// The image without its tag. `None` on rows from before the hub noted it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    pub from: String,
    pub to: String,
}

/// How far the way out of a deploy got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    Ended,
    /// Somebody else has the row, and with it the containers.
    Lost,
    /// The machine doesn't answer, or its engine refuses. The row stays as it is, without a runner.
    LetGo,
}

/// An old container that made room for a new one.
struct Stopped {
    /// From the question to its end. It may have answered all the while: one that ignores the
    /// signal does until it is killed.
    took: Duration,
    since: Instant,
}

impl Stopped {
    /// How long its service was down, for a new container that just started, or that just turned
    /// healthy: it may have answered long before its check was asked.
    fn told(&self, service: &str, until_healthy: bool) -> String {
        let down = self.since.elapsed().as_secs_f64().ceil();
        let took = self.took.as_secs_f64();
        let limit = if until_healthy {
            " at most, until it was healthy"
        } else {
            ""
        };
        let after = match took >= 1.0 {
            true => format!(", after its old container took {took:.0} s to stop"),
            false => String::new(),
        };

        format!("  {service} was down for {down:.0} s{limit}{after}")
    }
}

/// What a switch has started so far, and what of it is still to be proven.
struct Switched {
    /// How long each service was down.
    interruptions: Vec<String>,
    started: Started,
    /// Services with a check that nobody waited for since they started.
    unproven: BTreeSet<String>,
    /// One without a check was started since the last watch.
    has_news: bool,
    /// Every changed service whose turn is still to come answers from its old container.
    is_settled: bool,
    /// How often each that was watched had been started again when it had held for long enough.
    restarts: BTreeMap<String, i64>,
}

impl Switched {
    fn to(checked: BTreeSet<String>) -> Self {
        Self {
            interruptions: Vec::new(),
            started: Started {
                checked,
                settled: true,
                ..Started::default()
            },
            unproven: BTreeSet::new(),
            has_news: false,
            is_settled: true,
            restarts: BTreeMap::new(),
        }
    }

    /// Whether a watch would tell something new, and nothing that a container could be missing is still
    /// to come.
    fn can_be_watched(&self, stack: &Stack) -> bool {
        self.has_news && self.is_settled && self.unproven.is_empty() && !self.started.has_unfinished_job(stack)
    }

    fn started(&mut self, stack: &Stack, turn: &Turn, is_healthy: bool, has_replaced: bool) {
        let service = turn.service.clone();
        let is_checked = self.started.checked.contains(&service);
        self.started.containers.insert(service.clone(), turn.container.clone());
        self.started.settled &= turn.settled;
        self.is_settled = turn.settled;
        self.has_news |= self
            .started
            .watched(stack)
            .iter()
            .any(|watched| watched.name == service);
        if has_replaced {
            self.started.replaced.insert(service.clone());
        }
        if is_checked && !is_healthy {
            self.unproven.insert(service);
        }
    }

    /// A wait for a service came through.
    fn saw(&mut self, step: &Step) {
        match &step.wait {
            Some(wait) if wait.until == Until::Healthy => {
                self.unproven.remove(&wait.service);
            }
            Some(wait) => {
                self.started.containers.remove(&wait.service);
                // Those that ran beside it may have exited until it was through.
                self.started.replaced.clear();
            }
            None => {}
        }
    }
}

/// Why a way out can't go on now.
enum Stuck {
    Lost,
    Machine(String),
    /// It answers, and refuses what the way out can't do without.
    Refused(String),
}

/// What the deployment's row holds. `None` before its first container is made and after its end.
pub fn held(deployment: &Deployment) -> Option<Held> {
    let held = deployment.held.as_deref()?;

    serde_json::from_str(held)
        .inspect_err(|error| tracing::error!(deployment = deployment.id, %error, "What a deploy holds can't be read"))
        .ok()
}

/// What the deployment left running, by service.
pub fn placement(deployment: &Deployment) -> Placement {
    deployment
        .containers
        .as_deref()
        .and_then(|containers| serde_json::from_str(containers).ok())
        .unwrap_or_default()
}

pub(crate) fn json(value: &impl Serialize) -> Result<Option<String>, String> {
    serde_json::to_string(value).map(Some).map_err(|e| e.to_string())
}

async fn hold(deployment: &Deployment, held: &Held) -> Result<(), String> {
    update!(deploys::owned(deployment) {
        held: json(held)?,
        // Nobody finds the old containers as they were from the switch on...
        changed: Some(held.phase != Phase::Prepare),
    })
    .await
    .map_err(|e| e.to_string())?;

    deploys::keep(deployment).await
}

/// Notes why a deploy is about to be undone, so whoever finishes that says the same.
pub(crate) async fn call_off(deployment: &mut Deployment, reason: &str, cancelled: bool) -> Result<(), String> {
    let Some(mut held) = held(deployment) else {
        return Ok(());
    };
    held.reason = Some(reason.to_owned());
    held.cancelled = cancelled;
    hold(deployment, &held).await?;

    deploys::read_again(deployment).await
}

/// A deploy under way on its machine.
struct Rolling<'a> {
    service: &'a Service,
    deployment: &'a Deployment,
    containers: Containers,
    stack: Stack,
    /// The images the stack's names led to before the deploy fetched any. `None` until it asked.
    had: Option<BTreeMap<String, String>>,
    /// How long a new container has to stay up.
    watch: Duration,
    progress: &'a mut Progress,
}

/// Makes the containers of `stack` and switches to them. When it answers `Ok`, the row is in the
/// phase `Commit` and `settle` has the rest; on an error the row says what `undo` has to do.
pub(crate) async fn roll_out(
    service: &Service,
    stack: Stack,
    hub: &Hub,
    deployment: &Deployment,
    rollback: Option<&Rollback<'_>>,
    progress: &mut Progress,
) -> Result<(), Failure> {
    let containers = deploys::containers(service, hub).await.map_err(|e| e.to_string())?;
    let mut rolling = Rolling {
        service,
        deployment,
        containers,
        stack,
        had: None,
        watch: Duration::from_secs(hub.deploy_watch_seconds.into()),
        progress,
    };

    let current = rollbacks::current(service).await.map_err(|e| e.to_string())?;
    let only = rolling.only_these();
    let prepared = Box::pin(rolling.prepare(hub, rollback, current.as_ref(), only.as_ref())).await;
    if let Err(lost) = deploys::keep(deployment).await {
        return Err(prepared.err().unwrap_or_else(|| lost.into()));
    }
    // Also of a deploy that fails here: one image may have come before the next was refused.
    let images = machines::answer(rolling.containers.image_ids(&rolling.stack.image_references())).await;
    if let Ok(images) = &images
        && let Err(error) = rolling.note_fetched(images).await
    {
        tracing::error!(deployment = deployment.id, %error, "The cleanup won't know what this deploy fetched");
    }
    let old = prepared?;
    let images = images?;

    let placed = current.as_ref().map(placement).unwrap_or_default();
    let plan = Rollout::plan(
        &rolling.stack,
        &Known {
            old: &old,
            placed: &placed,
            images: &images,
            only: only.as_ref(),
        },
    );
    for service in &plan.unchanged {
        rolling.say(&format!("▸ {service} is unchanged and keeps running"));
    }
    if !plan.unheard.is_empty() {
        rolling.say(&format!(
            "  Not known yet in what keeps running {}. Stop, then Deploy if one needs it.",
            who_lacks_what(&plan.unheard)
        ));
    }
    for change in plan.changes.iter().filter(|change| !change.misled_by.is_empty()) {
        rolling.say(&format!(
            "▸ {} is made again, because this is new to it or leads elsewhere now: {}",
            change.service,
            a_few(&change.misled_by)
        ));
    }
    if plan.is_empty() {
        rolling.say("▸ Nothing changed: every container already runs this version.");
    }

    let mut held = Held {
        phase: Phase::Prepare,
        status: status_after(&rolling.progress.status_before, old.is_empty()),
        reason: None,
        cancelled: false,
        told: false,
        since: None,
        refusal: None,
        armed: false,
        old: Vec::new(),
        new: Vec::new(),
        remove: plan.dropped.clone(),
        save: match rollback {
            Some(rollback) => Some(Save::Rollback {
                replaces: rollback.replaces(),
            }),
            None => versions(deployment),
        },
    };
    // Before the row says that there is anything to undo, because it can still be refused.
    let digests = Box::pin(rolling.digests_of_updated(&images)).await;
    let pulled = Box::pin(image_updates::as_pulled(deployment, &digests))
        .await
        .map_err(|e| e.to_string())??;
    let mut made = Vec::new();
    if !plan.is_empty() {
        let can_change_restart = rolling
            .containers
            .can_change_restart()
            .await
            .map_err(|e| e.to_string())?;
        if !can_change_restart {
            let shares_data = !plan.sharing_data(&rolling.stack, &old).is_empty();
            held.armed = shares_data || plan.changes.iter().any(|change| change.exclusive);
            // From the first new container on, not only from the switch.
            if shares_data {
                rolling.warn_of_a_reboot().await;
            }
        }
        hold(deployment, &held).await?;
        image_updates::suspect(&pulled, &digests)
            .await
            .map_err(|e| e.to_string())?;
        made = Box::pin(rolling.create(&plan, can_change_restart)).await?;
        let checked = plan.checked(&rolling.stack, &made);
        held.new = made
            .iter()
            .zip(&plan.changes)
            .map(|(container, change)| {
                let is = |what: fn(&Stack, &StackService) -> bool| {
                    let mut services = rolling.stack.services.iter();
                    services.any(|service| service.name == change.service && what(&rolling.stack, service))
                };
                New {
                    service: change.service.clone(),
                    name: container.name.clone(),
                    id: container.id.clone(),
                    stays: is(rollout::is_to_stay),
                    checked: Some(checked.contains(&change.service)),
                    is_job: is(rollout::is_job),
                    beside: false,
                    restarts: 0,
                }
            })
            .collect();
        rolling.ask("the switch to the new containers").await?;
        if let Some(rollback) = rollback {
            rollback.check(service).await?;
        }
        Box::pin(deploys::check_ports_again(service)).await?;
        let turns = plan.turns(&rolling.stack, &old, &made, can_change_restart);
        rolling.warn(&plan, &old, &made);
        rolling.close_files(&turns).await?;
        held.phase = Phase::Switch;
        held.old = turns.iter().flat_map(|turn| &turn.aside).map(Old::from).collect();
        for new in &mut held.new {
            let name = rolling.stack.container_name(&new.service);
            let is_aside = held.old.iter().any(|old| old.name == name);
            new.beside = !is_aside && old.iter().any(|old| old.name == name && !is_done(old));
        }
        hold(deployment, &held).await?;
        let mut switched = Box::pin(rolling.switch(&mut held, &old, checked, turns, can_change_restart)).await?;
        let interruptions = std::mem::take(&mut switched.interruptions);
        Box::pin(rolling.prove(&plan, &made, switched, &mut held)).await?;
        for interruption in &interruptions {
            rolling.say(interruption);
        }
    }
    let next = match plan.is_empty() {
        true => "the deploy ended",
        false => "the old containers were removed",
    };
    rolling.ask(next).await?;

    held.phase = Phase::Commit;
    // Their service answers from now on, so an old one that comes back later wasn't missed since then.
    for old in &mut held.old {
        old.stopped_at = None;
        old.answered_at = None;
    }
    let (placement, images) = rolling.outcome(&plan, &old, &made, &placed);
    // A cancel that came since that question still counts: both write to this row, one after the other.
    let not_cancelled = deploys::owned(deployment).filter(Deployment::cancel_requested_at.is_null());
    let committed = update!(not_cancelled {
        held: json(&held)?,
        containers: json(&placement)?,
        images: images.map(Json),
        fetched_images: None::<Json<Vec<String>>>,
        changed: Some(!plan.is_empty()),
    })
    .await
    .map_err(|e| e.to_string())?;
    deploys::keep(deployment).await?;
    if committed == 0 {
        rolling.ask(next).await?;
        return Err("Its end could not be written down.".into());
    }
    // From here everything is read from the row, and nothing asks for a cancel any more.
    rolling.progress.past_cancelling = true;

    Ok(())
}

/// An old job that ended by itself. It is down, and nobody misses it.
fn is_done(old: &Existing) -> bool {
    old.ended_well && !old.has_to_stay()
}

/// "db was healthy", for a wait that somebody ended before.
fn proof_of(wait: &Wait) -> String {
    match wait.until {
        Until::Healthy => format!("{} was healthy", wait.service),
        Until::Finished => format!("{} had finished", wait.service),
    }
}

/// Which containers lack which names. Those that lack the same ones stand together.
fn who_lacks_what(unheard: &BTreeMap<String, BTreeSet<String>>) -> String {
    let mut lacking: BTreeMap<&BTreeSet<String>, Vec<&String>> = BTreeMap::new();
    for (service, names) in unheard {
        lacking.entry(names).or_default().push(service);
    }
    let parts: Vec<String> = lacking
        .into_iter()
        .map(|(names, services)| format!("({}): {}", a_few(services), a_few(names)))
        .collect();

    parts.join("; ")
}

/// "web, worker and seed"
fn listed(names: &[&str]) -> String {
    match names {
        [names @ .., last] if !names.is_empty() => format!("{} and {last}", names.join(", ")),
        names => names.concat(),
    }
}

/// The first three of these names, and how many more there are.
fn a_few<'a>(names: impl IntoIterator<Item = &'a String>) -> String {
    let mut names = names.into_iter();
    let shown: Vec<&str> = names.by_ref().take(3).map(String::as_str).collect();

    match names.count() {
        0 => shown.join(", "),
        more => format!("{} and {more} more", shown.join(", ")),
    }
}

/// What a service goes back to when its deploy ends without changing it. One whose status says no
/// more than that something was going on, or that never ran, has nothing to go back to.
pub(crate) fn status_after(before: &str, never_ran: bool) -> String {
    match before {
        "deploying" | "updating" | "new" => "failed",
        _ if never_ran => "failed",
        before => before,
    }
    .to_owned()
}

fn versions(deployment: &Deployment) -> Option<Save> {
    let updated = deployment.updated_images.as_ref()?;
    let changes: Vec<VersionChange> = updated
        .0
        .iter()
        .filter_map(|(service, change)| {
            Some(VersionChange {
                service: service.clone(),
                image: Some(without_tag(&change.image).to_owned()),
                from: tag_of(&change.image)?.to_owned(),
                to: change.version.clone()?,
            })
        })
        .collect();

    (!changes.is_empty()).then_some(Save::Versions { changes })
}

pub(crate) fn tag_of(image: &str) -> Option<&str> {
    let image = image.split('@').next()?;
    let (_, tag) = image.rsplit('/').next()?.split_once(':')?;

    Some(tag)
}

pub(crate) fn without_tag(image: &str) -> &str {
    let image = image.split('@').next().unwrap_or(image);
    let tag = tag_of(image).map_or(0, |tag| tag.len() + 1);

    &image[..image.len() - tag]
}

impl From<&Existing> for Old {
    fn from(container: &Existing) -> Self {
        Self {
            name: container.name.clone(),
            id: container.id.clone(),
            running: container.running,
            up: container.up,
            paused: container.paused,
            restart: container.restart.clone(),
            stays: container.has_to_stay(),
            untouched: !container.has_to_stay(),
            rerun: false,
            stopped_at: None,
            answered_at: None,
        }
    }
}

impl Rolling<'_> {
    fn say(&mut self, line: &str) {
        self.progress.log.push_str(line);
        self.progress.log.push('\n');
    }

    async fn ask(&mut self, next: &str) -> Result<(), Failure> {
        deploys::stop_if_asked(self.deployment, self.progress, next).await
    }

    /// Runs something that only looks at the machine, and drops it as soon as somebody wants the
    /// deploy stopped or has taken it over. `next` is what didn't come about then.
    async fn unless_stopped<T>(&mut self, next: &str, look: impl Future<Output = T>) -> Result<T, Failure> {
        let (deployment, progress) = (self.deployment, &mut *self.progress);
        let stopped = async {
            loop {
                task::sleep(ASKED_AGAIN).await;
                if let Err(failure) = deploys::stop_if_asked(deployment, progress, next).await {
                    return failure;
                }
                if let Err(lost) = deploys::keep(deployment).await {
                    return Failure::from(lost);
                }
            }
        };

        task::select! {
            seen = look => Ok(seen),
            failure = stopped => Err(failure),
        }
    }

    async fn standing(&self) -> Result<Vec<Existing>, Failure> {
        let found = self.containers.stack_standing(&self.service.app_name).await;

        Ok(found.map_err(|e| e.to_string())?)
    }

    async fn show(&self) -> Result<(), Failure> {
        Ok(deploys::save_log(self.deployment, &self.progress.log).await?)
    }

    /// Everything before the first new container. Answers with the service's containers.
    async fn prepare(
        &mut self,
        hub: &Hub,
        rollback: Option<&Rollback<'_>>,
        current: Option<&Deployment>,
        only: Option<&BTreeSet<String>>,
    ) -> Result<Vec<Existing>, Failure> {
        Box::pin(self.fit(hub, rollback)).await?;
        let old = Box::pin(self.clear(current)).await?;
        if let Some(only) = only {
            self.leave_the_others(only, &old, current)?;
        }
        for step in self.stack.prepare_steps() {
            self.step(&step, None).await?;
        }
        self.warn_of_missing_dns().await;

        // A pull or a build can take an hour, and what is good is left alone.
        let now = self.standing().await?;
        if let Some(only) = only {
            self.see_the_others_run(only, &now)?;
        }

        Ok(now)
    }

    /// Says when the containers can't find each other or the project's databases by name, which
    /// breaks most services of several parts and shows in none of the engine's answers.
    async fn warn_of_missing_dns(&mut self) {
        if self.stack.services.len() < 2 && self.stack.shared_networks.is_empty() {
            return;
        }
        // Both networks are from the same engine, so one tells. An engine that doesn't is no reason
        // to stop.
        if let Ok(false) = self.containers.has_dns(&self.stack.name).await {
            self.say(
                "! The containers can't find each other by name: Podman has no DNS on this service's network. Check \
                 the server on its page, which says what is missing. A network made before that was installed stays \
                 without it until it is removed and a deploy makes it again.",
            );
        }
    }

    /// Notes the images this deploy brought to the machine. One that was there under its name may
    /// be somebody's own.
    async fn note_fetched(&self, now: &BTreeMap<String, String>) -> laravel::Result<()> {
        let Some(had) = &self.had else {
            return Ok(());
        };
        let mut fetched: Vec<String> = now
            .iter()
            .filter(|(name, id)| !name.ends_with(id.as_str()) && had.get(*name) != Some(*id))
            .map(|(_, id)| id.clone())
            .collect();
        fetched.dedup();
        if fetched.is_empty() {
            return Ok(());
        }
        update!(deploys::owned(self.deployment) {
            fetched_images: Some(Json(fetched))
        })
        .await?;

        Ok(())
    }

    /// Makes the stack fit its machine, and builds what it needs the repository for.
    async fn fit(&mut self, hub: &Hub, rollback: Option<&Rollback<'_>>) -> Result<(), Failure> {
        deploys::fit_to_machine(&mut self.stack, self.service, &self.containers, &mut self.progress.log).await?;
        if let Some(rollback) = rollback {
            rollback.pin(&mut self.stack)?;
        }
        let names = self.stack.image_references();
        self.had = Some(self.containers.image_ids(&names).await.map_err(|e| e.to_string())?);

        // Only the images of the services an update names are fetched.
        if self.stack.builds() && self.only_these().is_none() {
            self.ask("the download of the source").await?;
            deploys::upload_source(
                self.service,
                &self.containers,
                &mut self.stack,
                hub,
                self.deployment,
                &mut self.progress.log,
            )
            .await?;
        }

        Ok(())
    }

    /// Takes away what an earlier deploy left half done, and answers with the service's
    /// containers.
    async fn clear(&mut self, current: Option<&Deployment>) -> Result<Vec<Existing>, Failure> {
        let found = self.standing().await?;
        let left = leftovers(&found, current);
        if left.is_empty() {
            return Ok(found);
        }

        for (id, name) in &left.remove {
            deploys::keep(self.deployment).await?;
            self.say(&format!("▸ Remove {name}, left by an earlier deploy"));
            self.containers.discard(id).await.map_err(|e| e.to_string())?;
        }
        for (id, name) in &left.rename {
            deploys::keep(self.deployment).await?;
            self.containers.take_over(name, id).await.map_err(|e| e.to_string())?;
        }

        self.standing().await
    }

    /// The services an automatic update changes, which compares nothing.
    fn only_these(&self) -> Option<BTreeSet<String>> {
        if self.deployment.trigger.as_deref() != Some(Trigger::Update.name()) {
            return None;
        }
        let updated = self.deployment.updated_images.as_ref();

        Some(
            updated
                .map(|images| images.0.keys().cloned().collect())
                .unwrap_or_default(),
        )
    }

    /// The digests of the image that each service an update names is about to run, given the `images`
    /// their names lead to now. A service is left out where the engine doesn't tell.
    async fn digests_of_updated(&self, images: &BTreeMap<String, String>) -> BTreeMap<String, Vec<String>> {
        let Some(only) = self.only_these() else {
            return BTreeMap::new();
        };
        let there = machines::answer(self.containers.images()).await.unwrap_or_default();
        let updated = self
            .stack
            .services
            .iter()
            .filter(|service| only.contains(&service.name));

        updated
            .filter_map(|service| {
                let id = images.get(service.image_to_run())?;
                let image = there.iter().find(|image| image.id == *id)?;
                Some((service.name.clone(), image.digests.clone()))
            })
            .collect()
    }

    /// Refuses an update while a service it doesn't name is down. A job may have ended.
    fn see_the_others_run(&self, only: &BTreeSet<String>, old: &[Existing]) -> Result<(), Failure> {
        let runs = |service: &StackService| {
            let name = self.stack.container_name(&service.name);
            old.iter().any(|container| container.name == name && container.up)
        };
        let is_down = |service: &&StackService| {
            !only.contains(&service.name) && !runs(service) && !rollout::is_job(&self.stack, service)
        };

        match self.stack.services.iter().find(is_down) {
            Some(service) => Err(format!("{} doesn't run, so nothing was updated.", service.name).into()),
            None => Ok(()),
        }
    }

    /// Keeps every service an update doesn't name on the image its container runs.
    fn leave_the_others(
        &mut self,
        only: &BTreeSet<String>,
        old: &[Existing],
        current: Option<&Deployment>,
    ) -> Result<(), Failure> {
        self.see_the_others_run(only, old)?;
        let ran = current.and_then(|current| current.images.as_ref());
        let mut pins = BTreeMap::new();
        for service in self
            .stack
            .services
            .iter()
            .filter(|service| !only.contains(&service.name))
        {
            let name = self.stack.container_name(&service.name);
            let container = old.iter().find(|container| container.name == name);
            let image = container
                .map(|container| container.image_id.clone())
                .or_else(|| ran?.0.get(&service.name).cloned());
            pins.extend(image.map(|image| (service.name.clone(), image)));
        }

        Ok(self.stack.pin_some(&pins).map_err(|e| e.to_string())?)
    }

    /// One step, unless somebody wants the deploy stopped or has taken it over. `doing` names the
    /// service and what is being done with it, for the reason when that fails.
    async fn step(&mut self, step: &Step, doing: Option<(&str, &str)>) -> Result<(), Failure> {
        // A container's policy is the hub's own bookkeeping...
        let is_quiet = step.args.first().is_some_and(|verb| verb == "update");
        self.ask(&format!("\u{201c}{}\u{201d}", step.title)).await?;
        deploys::keep(self.deployment).await?;
        if !is_quiet {
            let limit = step.wait.as_ref().map(|wait| wait.limit.as_secs());
            let limit = limit.map(|limit| format!(", {limit} s at most")).unwrap_or_default();
            self.say(&format!("▸ {}{limit}", step.title));
            // A wait can take minutes; show what it is waiting for while it does.
            self.show().await?;
        }

        let done = match &step.wait {
            Some(wait) => self.wait(wait).await?,
            None => self.containers.step(step).await,
        };
        // The engine answers with the container's name or ID, or the image's.
        let is_echo = |line: &str| step.args.last().is_some_and(|name| line.trim() == name) || is_image_id(line.trim());
        match done {
            Ok(output) if !is_quiet => {
                let news: Vec<&str> = output.lines().filter(|line| !is_echo(line)).collect();
                deploys::push_output(&mut self.progress.log, &news.join("\n"));
            }
            Ok(_) => {}
            Err(error) if step.may_fail => self.say(&format!("  (skipped: {error})")),
            Err(error) => {
                let is_start = step.args.first().is_some_and(|verb| verb == "start");
                let container = step.args.last().filter(|_| is_start);
                let mut failure = self
                    .failed(error, doing.map(|(service, _)| service), container.map(String::as_str))
                    .await;
                if let (Some((service, what)), None) = (doing, &step.wait) {
                    failure.reason = format!("{service} could not be {what}: {}", failure.reason);
                }
                return Err(failure);
            }
        }

        self.show().await
    }

    /// Waits for a container as long as nobody wants the deploy stopped.
    async fn wait(&mut self, wait: &Wait) -> Result<hub_ops::Result<String>, Failure> {
        let containers = self.containers.clone();

        self.unless_stopped(&proof_of(wait), containers.wait(wait, self.watch))
            .await
    }

    /// Why the engine's `error` ends the deploy. `started` is the container it refused to start.
    async fn failed(&mut self, error: OpsError, service: Option<&str>, started: Option<&str>) -> Failure {
        if let OpsError::Unhealthy {
            service,
            said: Some(said),
            ..
        } = &error
        {
            self.say(&format!("  The last check of {service} said {said}"));
        }
        let by_container = self.is_by_container(&error, started).await;

        Failure {
            reason: error.to_string(),
            service: match &error {
                // A wait may be for a neighbour.
                OpsError::Unhealthy { service, .. } | OpsError::Unseen { service, .. } => Some(service.clone()),
                _ => service.map(str::to_owned),
            },
            by_container,
        }
    }

    /// Whether a step failed because of the container it is about, and not because of its machine.
    async fn is_by_container(&self, error: &OpsError, started: Option<&str>) -> bool {
        match (error, started) {
            (OpsError::Unhealthy { .. }, _) => true,
            (OpsError::Failed { stderr, .. }, Some(name))
                if !self.containers.runtime().is_the_machines_fault(stderr) =>
            {
                // A connection that dropped says nothing about it either.
                let look = machines::answer(self.containers.stack_containers(&self.service.app_name)).await;
                look.is_ok_and(|found| {
                    found
                        .iter()
                        .find(|container| container.name == name)
                        .is_some_and(|container| !container.is_running())
                })
            }
            _ => false,
        }
    }

    /// Makes every new container, and starts none of them. A refusal here costs nothing.
    async fn create(&mut self, plan: &Rollout, can_change_restart: bool) -> Result<Vec<Existing>, Failure> {
        for change in &plan.changes {
            if let Some(step) = plan.create_step(&self.stack, &change.service, can_change_restart) {
                self.step(&step, Some((&change.service, "created"))).await?;
            }
        }
        let names: Vec<String> = plan
            .changes
            .iter()
            .map(|change| plan.container_of(&self.stack, &change.service))
            .collect();
        let made = self.containers.standing(&names).await.map_err(|e| e.to_string())?;

        names
            .iter()
            .map(|name| {
                let container = made.iter().find(|container| container.name == *name).cloned();
                container.ok_or_else(|| format!("{name} is gone right after it was made.").into())
            })
            .collect()
    }

    /// Says what the switch can cost, before anything stops.
    fn warn(&mut self, plan: &Rollout, old: &[Existing], made: &[Existing]) {
        let stays = |container: &&Existing| {
            let name = &container.name;
            plan.unchanged
                .iter()
                .any(|service| self.stack.container_name(service) == *name)
        };
        // The engine keeps a volume that another container has too.
        let kept: BTreeSet<&str> = made
            .iter()
            .chain(old.iter().filter(stays))
            .flat_map(Existing::unnamed_volumes)
            .map(|volume| volume.source.as_str())
            .collect();
        let lost_with = |container: &Existing| -> Vec<String> {
            let lost = container.unnamed_volumes();
            lost.filter(|volume| !kept.contains(volume.source.as_str()))
                .map(|volume| volume.target.clone())
                .collect()
        };
        for change in &plan.changes {
            let name = self.stack.container_name(&change.service);
            let Some(container) = old.iter().find(|container| container.name == name) else {
                continue;
            };
            for target in lost_with(container) {
                self.say(&format!(
                    "! {} keeps data in an unnamed volume at {target}. It is deleted with the old container: give it a \
                     name under volumes.",
                    change.service
                ));
            }
        }
        for container in old.iter().filter(|container| plan.dropped.contains(&container.name)) {
            let service = without_stack(self.service, &container.name);
            for target in lost_with(container) {
                self.say(&format!(
                    "! {service} keeps data in an unnamed volume at {target}. It is deleted with its container, which \
                     the Compose file no longer lists."
                ));
            }
        }
    }

    /// Says what a machine that restarts in the middle can do, on an engine that can't change a
    /// restart policy.
    async fn warn_of_a_reboot(&mut self) {
        let version = self.containers.version().await.unwrap_or_default();
        let version = version.splitn(3, '.').take(2).collect::<Vec<_>>().join(".");
        self.say(&format!(
            "! Podman {version} can't change how a container restarts; 5.1 can. A reboot in the middle of a deploy \
             can start the old and the new container together."
        ));
    }

    /// Ends the files and terminals somebody has open on the volumes of the containers that are
    /// about to stop.
    async fn close_files(&self, turns: &[Turn]) -> Result<(), Failure> {
        let volumes: BTreeSet<String> = turns
            .iter()
            .flat_map(|turn| &turn.aside)
            .flat_map(|container| &container.mounts)
            .filter(|mount| mount.kind != MountKind::Path)
            .map(|mount| mount.source.clone())
            .collect();
        if volumes.is_empty() {
            return Ok(());
        }
        let volumes: Vec<String> = volumes.into_iter().collect();

        Ok(self.containers.close_files(&volumes).await.map_err(|e| e.to_string())?)
    }

    /// Stops what is in the way of each new container and starts that. What it answers about down time
    /// is only true once the new ones are proven: until then an old one may have to come back.
    async fn switch(
        &mut self,
        held: &mut Held,
        old: &[Existing],
        checked: BTreeSet<String>,
        turns: Vec<Turn>,
        can_change_restart: bool,
    ) -> Result<Switched, Failure> {
        let mut switched = Switched::to(checked);
        let mut stopped: BTreeMap<String, Stopped> = BTreeMap::new();
        let mut aside: BTreeSet<String> = BTreeSet::new();
        for turn in turns {
            let service = turn.service.as_str();
            let waits_for_health = turn.start.iter().any(|step| step.wait.is_some());
            // One that ended at once is down for as long as a neighbour is waited for.
            if !turn.waits.is_empty() && switched.can_be_watched(&self.stack) {
                self.see_them_up(&mut switched).await?;
            }
            for step in &turn.waits {
                self.step(step, Some((service, "started"))).await?;
                switched.saw(step);
                self.note_health(held, step).await?;
            }
            // Or only now, because what was waited for can be what another one needs to stay up.
            if (waits_for_health || !turn.hold.is_empty()) && switched.can_be_watched(&self.stack) {
                self.see_them_up(&mut switched).await?;
            }
            for step in &turn.hold {
                let old = turn.aside.iter().find(|old| step.args.last() == Some(&old.name));
                if let Some(old) = old {
                    self.note_a_finished_job(held, &old.id).await?;
                }
                let asked = Instant::now();
                self.step(step, Some((service, "replaced"))).await?;
                let is_stop = step.args.first().is_some_and(|verb| verb == "stop");
                if let Some(old) = old.filter(|old| old.running && is_stop) {
                    let took = asked.elapsed();
                    let since = Instant::now();
                    stopped.insert(old.name.clone(), Stopped { took, since });
                    self.note_a_stop(held, &old.id).await?;
                }
            }
            self.see_them_rest(&turn, can_change_restart).await?;
            aside.extend(turn.aside.iter().map(|old| old.name.clone()));
            let own = self.stack.container_name(service);
            let old_one_runs = old.iter().any(|old| old.name == own && old.up);
            if old_one_runs && !aside.contains(&own) && self.has_neighbours() {
                self.say(&format!(
                    "  {service} runs beside the old one until the deploy is through. Its neighbours can reach either."
                ));
            }
            for step in &turn.start {
                if let Err(failure) = self.step(step, Some((service, "started"))).await {
                    self.quote(&turn.container).await;
                    return Err(failure);
                }
            }
            if let Some(stopped) = stopped.get(&own) {
                switched.interruptions.push(stopped.told(service, waits_for_health));
            }
            // One without a check answers from its start, as far as anybody can tell.
            if waits_for_health || !switched.started.checked.contains(service) {
                self.note_an_answer(held, service).await?;
            }
            let has_replaced = old_one_runs || turn.aside.iter().any(|old| old.up);
            switched.started(&self.stack, &turn, waits_for_health, has_replaced);
        }

        Ok(switched)
    }

    /// Notes of an old job that is about to stop whether it still runs. One that ended by itself since the
    /// deploy began must not run a second time when the deploy is undone.
    async fn note_a_finished_job(&mut self, held: &mut Held, id: &str) -> Result<(), Failure> {
        let Some(old) = held.old.iter_mut().find(|old| old.id == id && old.untouched) else {
            return Ok(());
        };
        let found = self.containers.standing(&[id.to_owned()]).await;
        if let Some(now) = found.map_err(|e| e.to_string())?.first() {
            old.running = now.running;
            old.up &= now.up;
        }
        old.untouched = false;

        Ok(hold(self.deployment, held).await?)
    }

    /// Notes since when an old container is down, for whoever starts it again.
    async fn note_a_stop(&mut self, held: &mut Held, id: &str) -> Result<(), Failure> {
        let Some(old) = held.old.iter_mut().find(|old| old.id == id && old.up) else {
            return Ok(());
        };
        old.stopped_at = Some(laravel::now().timestamp());

        Ok(hold(self.deployment, held).await?)
    }

    /// Notes since when the new container of a service answers in the place of the old one, for an undo
    /// that comes much later.
    async fn note_an_answer(&self, held: &mut Held, service: &str) -> Result<(), Failure> {
        let name = self.stack.container_name(service);
        let is_away = |old: &&mut Old| old.name == name && old.stopped_at.is_some() && old.answered_at.is_none();
        let Some(old) = held.old.iter_mut().find(is_away) else {
            return Ok(());
        };
        old.answered_at = Some(laravel::now().timestamp());

        Ok(hold(self.deployment, held).await?)
    }

    /// `note_an_answer` for the service that `step` waited for until it was healthy.
    async fn note_health(&self, held: &mut Held, step: &Step) -> Result<(), Failure> {
        match &step.wait {
            Some(wait) if wait.until == Until::Healthy => self.note_an_answer(held, &wait.service).await,
            _ => Ok(()),
        }
    }

    /// Whether other containers ask for these by name.
    fn has_neighbours(&self) -> bool {
        self.stack.services.len() > 1 || !self.stack.shared_networks.is_empty()
    }

    /// Makes sure that nothing set aside for a new container runs when that one starts. The look the
    /// turn was planned from is older than the pulls, and a machine that restarts just now
    /// brings back what was stopped already.
    async fn see_them_rest(&mut self, turn: &Turn, can_change_restart: bool) -> Result<(), Failure> {
        if turn.aside.is_empty() {
            return Ok(());
        }
        let containers = self.containers.clone();
        let stack = self.service.app_name.clone();
        let ids = turn.aside.iter().map(|old| old.id.clone()).collect();
        let mut standstill = Standstill::of(&containers, &stack).among(ids);
        if can_change_restart {
            standstill = standstill.at_a_glance();
        }

        loop {
            let moving = standstill.moving().await?;
            if moving.is_empty() {
                return Ok(());
            }
            for name in moving {
                let doing = (turn.service.as_str(), "replaced");
                self.step(&rollout::stop_again(&name, &stack), Some(doing)).await?;
            }
        }
    }

    /// The last look at every new container before the old ones go.
    async fn prove(
        &mut self,
        plan: &Rollout,
        made: &[Existing],
        mut switched: Switched,
        held: &mut Held,
    ) -> Result<(), Failure> {
        for step in plan.last_waits(&self.stack, made, &switched.unproven) {
            let service = step.wait.as_ref().map(|wait| wait.service.clone()).unwrap_or_default();
            if let Err(failure) = self.step(&step, Some((&service, "checked"))).await {
                self.quote(&plan.container_of(&self.stack, &service)).await;
                return Err(failure);
            }
            switched.saw(&step);
            self.note_health(held, &step).await?;
        }
        let watched = switched.started.watched(&self.stack);
        let unsure = watched
            .iter()
            .filter(|service| rollout::is_to_stay(&self.stack, service))
            .count();
        self.see_them_up(&mut switched).await?;
        match unsure {
            0 => {}
            1 => self.say("  Without a health check the hub can only tell that it started, not that it works."),
            _ => self.say("  Without a health check the hub can only tell that they started, not that they work."),
        }
        self.note_restarts(&mut held.new, &switched.restarts).await;

        // The first answers can be minutes old by now. All in one go: each look may be too short for
        // anybody to ask whether the deploy is still wanted.
        let waits = plan.last_waits(&self.stack, made, &BTreeSet::new());
        let waits: Vec<Wait> = waits.into_iter().filter_map(|step| step.wait).collect();
        let (containers, needs) = (self.containers.clone(), self.watch);
        let round = async {
            for wait in waits.iter().filter(|wait| wait.until == Until::Healthy) {
                if let Err(error) = containers.wait(wait, needs).await {
                    return Some((wait, error));
                }
            }
            None
        };
        let Some((wait, error)) = self
            .unless_stopped("the new containers were proven", Box::pin(round))
            .await?
        else {
            return Ok(());
        };
        let failure = self.failed(error, Some(&wait.service), None).await;
        self.quote(&wait.container).await;

        Err(failure)
    }

    /// Notes the counts that `failed_since` compares with. One that was `watched` has the count of its own
    /// proof: it may have begun to crash while the others were still watched. A count that can't be read
    /// stays 0, and then the commit watches the container once more.
    async fn note_restarts(&self, proven: &mut [New], watched: &BTreeMap<String, i64>) {
        let listed = self.containers.stack_containers(&self.service.app_name).await;
        let listed = listed.unwrap_or_default();
        for new in proven {
            if let Some(restarts) = watched.get(&new.service) {
                new.restarts = *restarts;
            } else if let Some(container) = listed.iter().find(|container| container.id == new.id) {
                new.restarts = container.restarts;
            }
        }
    }

    /// Watches what was started so far and has no check. Fails a deploy whose containers don't stay up,
    /// and one that can't see whether they do: the old ones go only for new ones that are proven.
    async fn see_them_up(&mut self, switched: &mut Switched) -> Result<(), Failure> {
        let watched = switched.started.watched(&self.stack);
        if watched.is_empty() {
            return Ok(());
        }
        let names: Vec<&str> = watched.iter().map(|service| service.name.as_str()).collect();
        // One that may end needs no check.
        let why = match watched.iter().any(|service| rollout::is_to_stay(&self.stack, service)) {
            false => "",
            true if names.len() == 1 => ": it has no health check",
            true => ": they have no health check",
        };
        let line = format!("▸ Watch {} for {} s{why}", listed(&names), self.watch.as_secs());
        self.say(&line);
        self.show().await?;

        let (containers, stack) = (self.containers.clone(), self.stack.clone());
        let look = containers.stay_up(&stack, &switched.started, self.watch);
        let fallen = match self.unless_stopped("the new containers were proven", look).await? {
            Ok(Ok(restarts)) => {
                switched.started.replaced.clear();
                switched.has_news = false;
                switched.restarts = restarts;
                return Ok(());
            }
            Ok(Err(fallen)) => fallen,
            Err(error) => return Err(format!("Could not see whether the new containers stay up: {error}").into()),
        };
        self.quote(&fallen.container).await;
        if fallen.at_first_exit {
            self.say(
                "  Without a health check it has to run on from its first start. An app that starts more than once needs \
                 one: the hub then waits until it is healthy.",
            );
        }

        Err(Failure {
            reason: format!("{} doesn't stay up: it {}.", fallen.service, fallen.reason),
            service: Some(fallen.service),
            by_container: true,
        })
    }

    /// Puts the last lines of a container that failed into the deploy's log.
    async fn quote(&mut self, container: &str) {
        if self.progress.cancelled {
            return;
        }
        if let Ok(output) = self.containers.logs(container, deploys::LAST_LINES).await
            && !output.trim().is_empty()
        {
            self.say(&format!("  The last lines of {container}:"));
            deploys::push_output(&mut self.progress.log, &output);
        }
    }

    /// What runs once the deploy is through: the container and the image of every service.
    /// Without an image there is no way back to this deploy, which the log says then.
    fn outcome(
        &mut self,
        plan: &Rollout,
        old: &[Existing],
        made: &[Existing],
        placed: &Placement,
    ) -> (Placement, Option<BTreeMap<String, String>>) {
        let mut placement = Placement::new();
        let mut images = Vec::new();
        for service in &self.stack.services {
            let name = plan.container_of(&self.stack, &service.name);
            let container = made.iter().chain(old).find(|container| container.name == name);
            images.push((
                service.name.clone(),
                container.map(|container| container.image_id.clone()),
            ));
            let kept = placed
                .get(&service.name)
                .filter(|_| plan.unchanged.contains(&service.name));
            let left = match (kept, container, self.stack.settings_of(&service.name)) {
                (Some(kept), ..) => kept.clone(),
                (None, Some(container), Some(settings)) => Placed {
                    id: container.id.clone(),
                    settings,
                },
                _ => continue,
            };
            placement.insert(service.name.clone(), left);
        }

        (placement, rollbacks::ran(images, &mut self.progress.log))
    }
}

/// Containers of a deploy that ended without them, and one in service that was never renamed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Leftovers {
    /// The ID and the name of each. By its name somebody else's could go.
    pub remove: Vec<(String, String)>,
    /// The ID of each and the name it should have.
    pub rename: Vec<(String, String)>,
}

impl Leftovers {
    pub fn is_empty(&self) -> bool {
        self.remove.is_empty() && self.rename.is_empty()
    }
}

/// The only place that decides about a `next.` container outside a running deploy, and about the
/// `try.` ones that older hubs tried new versions out with. For callers that made sure first that no deployment of the service is unfinished or has `held`.
pub fn leftovers(containers: &[Existing], current: Option<&Deployment>) -> Leftovers {
    let in_service: BTreeSet<String> = current
        .map(placement)
        .unwrap_or_default()
        .into_values()
        .map(|placed| placed.id)
        .collect();
    let mut left = Leftovers::default();

    for container in containers.iter().filter(|container| is_on_trial(&container.name)) {
        match container.name.strip_prefix(NEXT) {
            // Without another one of its name, one that runs is all there is of its service.
            Some(name)
                if in_service.contains(&container.id)
                    || container.running && containers.iter().all(|other| other.name != name) =>
            {
                left.rename.push((container.id.clone(), name.to_owned()));
            }
            _ => left.remove.push((container.id.clone(), container.name.clone())),
        }
    }

    left
}

/// Removes what a deploy made that never got to the switch, also one of an older hub. By ID: whoever took the row over
/// meanwhile may have made others with the same names.
pub(crate) async fn drop_trials(
    containers: &Containers,
    app_name: &str,
    deployment: &Deployment,
) -> Result<(), String> {
    for container in containers.stack_containers(app_name).await.map_err(|e| e.to_string())? {
        if is_on_trial(&container.name) {
            deploys::keep(deployment).await?;
            containers.discard(&container.id).await.map_err(|e| e.to_string())?;
        }
    }

    Ok(())
}

/// Something a way out can't do without, asked a few times. An engine that still answers has
/// refused, and what it said comes back as the inner error.
async fn insist<T, F>(
    containers: &Containers,
    service: &Service,
    deployment: &Deployment,
    work: impl Fn() -> F,
) -> Result<Result<T, String>, Stuck>
where
    F: Future<Output = hub_ops::Result<T>>,
{
    let mut tries = 0;
    loop {
        deploys::keep(deployment).await.map_err(|_| Stuck::Lost)?;
        let error = match work().await {
            Ok(done) => return Ok(Ok(done)),
            Err(error) => error.to_string(),
        };
        tries += 1;
        if tries == TRIES {
            return match machines::answer(containers.stack_containers(&service.app_name)).await {
                Ok(_) => Ok(Err(error)),
                Err(silence) => Err(Stuck::Machine(silence)),
            };
        }
        task::sleep(BETWEEN_TRIES).await;
    }
}

/// Takes the new containers away, puts back the old ones that stopped for them, and ends the
/// deployment, all as its row says. The machine may go silent meanwhile: the row stays then, for
/// somebody to try again.
pub async fn undo(hub: &Hub, deployment: &mut Deployment, mut log: String) -> laravel::Result<Way> {
    let Some(mut held) = held(deployment) else {
        return Ok(Way::Lost);
    };
    let service = Service::find_or_fail(deployment.service_id).await?;
    let containers = deploys::containers(&service, hub).await?;
    let is_new = held.old.is_empty() && held.status == "failed";
    let is_untouched = held.phase == Phase::Prepare;
    log.push_str(match is_new || is_untouched || held.old.is_empty() {
        true => "▸ Remove the new containers\n",
        false => "▸ Put the version before it back\n",
    });

    let Back {
        runs,
        again,
        troubles,
        leftovers,
        down_already,
        crashing,
    } = match Box::pin(put_back(hub, &containers, &service, deployment, &mut held, &mut log)).await {
        Ok(back) => back,
        Err(stuck) => return let_go(deployment, held, &service, log, stuck).await,
    };
    let down = (!down_already.is_empty()).then(|| {
        let (verb, them) = match down_already.len() {
            1 => ("doesn't", "it"),
            _ => ("don't", "them"),
        };
        format!(
            "The old {} {verb} run, and this deploy did not stop {them}.",
            down_already.join(" and the old ")
        )
    });
    let is_in_part = down.is_some() || !crashing.is_empty();
    let mut left = match (troubles.is_empty(), runs) {
        (false, true) => format!("The version before it runs again, but {}", troubles.join(" ")),
        (false, false) => format!("The version before it is not back: {}", troubles.join(" ")),
        (true, true) if is_untouched => STILL_RUNS.to_owned(),
        (true, true) if is_in_part && again.is_empty() => String::new(),
        (true, true) if is_in_part => format!("The old {} runs again.", again.join(" and the old ")),
        (true, true) if held.old.is_empty() => NEVER_STOPPED.to_owned(),
        (true, true) => BACK_AGAIN.to_owned(),
        (true, false) if is_new || !crashing.is_empty() => String::new(),
        (true, false) if is_untouched => UNTOUCHED.to_owned(),
        (true, false) if held.old.iter().any(|old| old.paused) => {
            "The version before it is in place again and paused, as it was.".to_owned()
        }
        (true, false) => "The version before it is in place again and stopped, as it was.".to_owned(),
    };
    if let Some(down) = down {
        left = format!("{left} {down}").trim_start().to_owned();
    }
    if !crashing.is_empty() {
        left = format!("{left} {}", as_before(&crashing)).trim_start().to_owned();
    }
    if !leftovers.is_empty() {
        let names = leftovers.join(", ");
        left.push_str(&format!(
            " Not removed, but stopped: {names}. The next deploy tries again."
        ));
        left = left.trim_start().to_owned();
    }
    let reason = held.reason.unwrap_or_else(|| operations::CUT_OFF.to_owned());
    let end = match held.cancelled {
        true => End::Cancelled(deploys::sentences(&reason, &left)),
        false => End::Failed {
            reason,
            still_runs: runs && troubles.is_empty() && !is_in_part,
            left,
        },
    };
    let ending = Ending {
        end,
        service_status: Some(match troubles.is_empty() {
            true => held.status,
            false => "failed".into(),
        }),
        // Whatever could not be put back is not what the last good deploy left.
        changed: Some(!troubles.is_empty()),
    };

    ended(deployment, ending, log).await
}

/// How the way back ended.
struct Back {
    /// Whether anything of the service runs.
    runs: bool,
    /// Services whose old container had stopped and runs again.
    again: Vec<String>,
    /// What could not be put back.
    troubles: Vec<String>,
    /// New containers that are stopped, because they could not be removed.
    leftovers: Vec<String>,
    /// Services whose old container doesn't run, though the deploy never stopped it.
    down_already: Vec<String>,
    /// Services whose old container crashed all the time before the deploy, and does again.
    crashing: Vec<String>,
}

async fn put_back(
    hub: &Hub,
    containers: &Containers,
    service: &Service,
    deployment: &Deployment,
    held: &mut Held,
    log: &mut String,
) -> Result<Back, Stuck> {
    let look = || machines::answer(containers.stack_containers(&service.app_name));
    let listed = look().await.map_err(Stuck::Machine)?;
    let mut trials: Vec<&str> = listed
        .iter()
        .map(|container| container.name.as_str())
        .filter(|name| is_on_trial(name))
        .collect();
    // The last to start is the first to go.
    trials.sort_by_key(|name| std::cmp::Reverse(held.new.iter().position(|new| new.name == *name)));
    leave_out_what_served(containers, service, deployment, held).await?;
    let mut troubles = Vec::new();
    let mut leftovers = Vec::new();
    let mut still_run = Vec::new();
    // Stopped, and on their feet again after the next reboot.
    let mut armed = Vec::new();

    for name in trials {
        if let Err(error) = insist(containers, service, deployment, || containers.discard(name)).await? {
            log.push_str(&format!("! {name} was not removed: {error}\n"));
            match Box::pin(stop_instead(containers, service, deployment, name)).await? {
                Some(new) if new.running => still_run.push(new),
                Some(new) => {
                    leftovers.push(new.name.clone());
                    armed.extend((new.restart != "no").then_some(new));
                }
                None => {}
            }
        }
    }

    // One whose policy could be changed starts beside such a new one, but not with the machine until
    // that is gone.
    let can_change_restart = !armed.is_empty()
        && insist(containers, service, deployment, || containers.can_change_restart())
            .await?
            .map_err(Stuck::Refused)?;
    let mut waits = None;
    let mut down: BTreeSet<String> = BTreeSet::new();
    let mut finished: BTreeSet<String> = BTreeSet::new();
    for mut old in held.old.clone() {
        let name = old.name.clone();
        let label = without_stack(service, &name);
        let asked = [old.id.clone()];
        let now = insist(containers, service, deployment, || containers.standing(&asked)).await?;
        let now = match now.map(|mut found| found.pop()) {
            Ok(Some(now)) => now,
            Ok(None) => {
                troubles.push(format!("{label} is gone from the machine."));
                down.insert(old.id.clone());
                continue;
            }
            Err(error) => {
                troubles.push(format!("{label} could not be looked at: {error}"));
                down.insert(old.id.clone());
                continue;
            }
        };
        // Two of them on the same data can destroy it, which is worse than none.
        if let Some(new) = still_run.iter().find(|new| now.is_in_the_way_of(new)) {
            waits = Some(format!(
                "{label} can't start again while {} runs, and that can't be stopped.",
                new.name
            ));
            continue;
        }
        if (old.untouched || old.rerun) && now.ended_well {
            finished.insert(old.id.clone());
            continue;
        }
        let beside: Vec<&Existing> = armed.iter().filter(|new| now.is_in_the_way_of(new)).collect();
        if can_change_restart && !beside.is_empty() {
            "no".clone_into(&mut old.restart);
        }
        // Its engine may have brought one back since it was stopped.
        if let Some(new) = Box::pin(woken(containers, service, deployment, &beside)).await? {
            waits = Some(format!("{label} can't start again while {} runs.", new.name));
            continue;
        }
        // One that failed since is told of below, with the others that don't stay up.
        old.running &= !old.rerun || now.running;
        let returned = Box::pin(bring_back(containers, service, deployment, &old, &now, log)).await?;
        // The way back may be tried again, and half of its work twice can be worse than once.
        let is_job_again = old.running && !old.stays && !returned.is_down;
        if let Some(job) = held.old.iter_mut().find(|job| is_job_again && job.id == old.id) {
            job.rerun = true;
            hold(deployment, held).await.map_err(|_| Stuck::Lost)?;
        }
        if returned.is_down {
            down.insert(old.id);
        }
        troubles.extend(returned.troubles);
    }
    let waits = waits.or_else(|| {
        let new = still_run.first()?;
        Some(format!("{} still runs and can't be stopped.", new.name))
    });
    if let Some(waits) = waits {
        return Err(Stuck::Refused(waits));
    }
    if !armed.is_empty() {
        let standing = insist(containers, service, deployment, || {
            containers.stack_standing(&service.app_name)
        })
        .await?
        .map_err(Stuck::Refused)?;
        for new in &armed {
            // By the policy an old one gets back in the end, whatever it has now.
            let is_to_restart = |old: &&Existing| {
                old.restart != "no" || held.old.iter().any(|was| was.id == old.id && was.restart != "no")
            };
            let in_the_way: Vec<&Existing> = standing
                .iter()
                .filter(|old| !is_on_trial(&old.name) && old.is_in_the_way_of(new))
                .collect();
            let would = match (in_the_way.iter().copied().find(is_to_restart), in_the_way.first()) {
                (Some(old), _) => format!("start beside {} when the machine restarts", old.name),
                (None, Some(old)) => format!("start when the machine restarts, and {} would not", old.name),
                (None, None) => continue,
            };
            return Err(Stuck::Refused(format!(
                "{} is stopped but can't be removed. It would {would}.",
                new.name
            )));
        }
    }

    let is_back = |old: &&Old| !down.contains(&old.id) && !finished.contains(&old.id);
    let back: Vec<Old> = held.old.iter().filter(is_back).cloned().collect();
    for (id, trouble) in Box::pin(fallen_again(hub, containers, service, deployment, &back)).await? {
        down.insert(id);
        troubles.push(trouble);
    }
    let crashing = Box::pin(still_crashing(hub, containers, service, deployment, &back)).await?;
    let crashes = |name: &str| crashing.iter().any(|old| old.name == name);
    let ran = |old: &Old| old.running && !old.paused && !finished.contains(&old.id) && !crashes(&old.name);
    let runs = match held.old.iter().any(ran) {
        true => held.old.iter().any(|old| ran(old) && !down.contains(&old.id)),
        false => {
            let listed = look().await.map_err(Stuck::Machine)?;
            let is_one = |container: &Container| {
                container.is_running() && !is_on_trial(&container.name) && !crashes(&container.name)
            };
            listed.iter().any(is_one)
        }
    };

    let down_already = match held.phase == Phase::Switch && runs {
        true => Box::pin(down_already(containers, service, deployment, held)).await?,
        false => Vec::new(),
    };
    let is_again = |old: &&Old| ran(old) && !down.contains(&old.id);
    let again = held.old.iter().filter(is_again);

    Ok(Back {
        runs,
        again: again.map(|old| without_stack(service, &old.name).to_owned()).collect(),
        troubles,
        leftovers,
        down_already,
        crashing: crashing
            .iter()
            .map(|old| without_stack(service, &old.name).to_owned())
            .collect(),
    })
}

/// Takes the time in which a new container answered out of the time its old one was away, right before
/// the new ones go. One that is no good by now may have stopped answering at any moment since.
async fn leave_out_what_served(
    containers: &Containers,
    service: &Service,
    deployment: &Deployment,
    held: &mut Held,
) -> Result<(), Stuck> {
    if held.old.iter().all(|old| old.stopped_at.is_none()) {
        return Ok(());
    }
    let ids: Vec<String> = held.new.iter().map(|new| new.id.clone()).collect();
    // Without an answer all of it counts, which the log calls a limit.
    let made = machines::answer(containers.standing(&ids)).await.unwrap_or_default();
    let serves = |name: &str| {
        let new = held
            .new
            .iter()
            .find(|new| format!("{}-{}", service.app_name, new.service) == name);
        new.is_some_and(|new| made.iter().any(|now| now.id == new.id && new.is_good(now)))
    };
    let now = laravel::now().timestamp();
    let mut has_news = false;
    for old in &mut held.old {
        if let Some(stopped) = old.stopped_at.filter(|_| serves(&old.name)) {
            let away = old.answered_at.unwrap_or(now).duration_since(stopped);
            // The same difference again, should this be tried once more.
            old.stopped_at = Some(now - away);
            old.answered_at = Some(now);
            has_news = true;
        }
    }
    if has_news {
        hold(deployment, held).await.map_err(|_| Stuck::Lost)?;
    }

    Ok(())
}

/// The changed services whose old container doesn't run, though nobody stopped it.
async fn down_already(
    containers: &Containers,
    service: &Service,
    deployment: &Deployment,
    held: &Held,
) -> Result<Vec<String>, Stuck> {
    let standing = insist(containers, service, deployment, || {
        containers.stack_standing(&service.app_name)
    })
    .await?
    .map_err(Stuck::Refused)?;
    let is_down = |new: &&New| {
        let name = format!("{}-{}", service.app_name, new.service);
        // One that ran, or that its engine started over and over, was started and watched again.
        if held.old.iter().any(|old| old.name == name && old.running) {
            return false;
        }
        match standing.iter().find(|old| old.name == name) {
            Some(old) => !old.up && !old.paused && !is_done(old),
            None => new.beside,
        }
    };

    Ok(held.new.iter().filter(is_down).map(|new| new.service.clone()).collect())
}

/// The Compose service of an old container.
fn without_stack<'a>(service: &Service, container: &'a str) -> &'a str {
    container
        .strip_prefix(&format!("{}-", service.app_name))
        .unwrap_or(container)
}

/// Those of the old containers that ran before and don't stay up now that they are back, by ID, and
/// what to say of each. A new version may have changed the data they live on.
async fn fallen_again(
    hub: &Hub,
    containers: &Containers,
    service: &Service,
    deployment: &Deployment,
    back: &[Old],
) -> Result<Vec<(String, String)>, Stuck> {
    let ran: Vec<&Old> = back.iter().filter(|old| old.up).collect();
    let fallen = watch_again(hub, containers, service, deployment, &ran).await?;

    Ok(fallen
        .into_iter()
        .map(|(old, fallen)| {
            let trouble = format!(
                "{} was started again and doesn't stay up: it {}.",
                fallen.service, fallen.reason
            );
            (old.id.clone(), trouble)
        })
        .collect())
}

/// Those of the old containers that only ran between two crashes before, and still do. That is no
/// trouble of this deploy, and no version that runs either.
async fn still_crashing<'a>(
    hub: &Hub,
    containers: &Containers,
    service: &Service,
    deployment: &Deployment,
    back: &'a [Old],
) -> Result<Vec<&'a Old>, Stuck> {
    let crashed: Vec<&Old> = back
        .iter()
        .filter(|old| old.running && !old.up && !old.paused)
        .collect();
    let fallen = watch_again(hub, containers, service, deployment, &crashed).await?;

    Ok(fallen.into_iter().map(|(old, _)| old).collect())
}

/// What to say of the services in `still_crashing`.
fn as_before(crashing: &[String]) -> String {
    let verb = if crashing.len() == 1 { "doesn't" } else { "don't" };

    format!(
        "The old {} {verb} stay up, and didn't before this deploy.",
        crashing.join(" and the old ")
    )
}

/// Watches old containers that were started again, and answers with those that don't stay up.
async fn watch_again<'a>(
    hub: &Hub,
    containers: &Containers,
    service: &Service,
    deployment: &Deployment,
    back: &[&'a Old],
) -> Result<Vec<(&'a Old, Fallen)>, Stuck> {
    let returned: Vec<Returned> = back
        .iter()
        .map(|old| Returned {
            service: without_stack(service, &old.name).to_owned(),
            container: old.name.clone(),
            restart: old.restart.clone(),
            stays: old.stays,
        })
        .collect();
    let watch = Duration::from_secs(hub.deploy_watch_seconds.into());
    let fallen = insist(containers, service, deployment, || {
        containers.stay_back(&service.app_name, &returned, watch)
    })
    .await?
    .map_err(Stuck::Refused)?;

    Ok(fallen
        .into_iter()
        .filter_map(|fallen| {
            let old = *back.iter().find(|old| old.name == fallen.container)?;
            Some((old, fallen))
        })
        .collect())
}

/// The first of these stopped containers that runs again and can't be stopped.
async fn woken(
    containers: &Containers,
    service: &Service,
    deployment: &Deployment,
    stopped: &[&Existing],
) -> Result<Option<Existing>, Stuck> {
    if stopped.is_empty() {
        return Ok(None);
    }
    let ids: Vec<String> = stopped.iter().map(|new| new.id.clone()).collect();
    let found = insist(containers, service, deployment, || containers.standing(&ids))
        .await?
        .map_err(Stuck::Refused)?;
    for new in found.iter().filter(|new| new.running) {
        let now = Box::pin(stop_instead(containers, service, deployment, &new.name)).await?;
        if let Some(new) = now.filter(|now| now.running) {
            return Ok(Some(new));
        }
    }

    Ok(None)
}

/// Stops a new container that can't be removed, for good, and answers with how it stands then. `None`
/// when it is gone after all.
async fn stop_instead(
    containers: &Containers,
    service: &Service,
    deployment: &Deployment,
    name: &str,
) -> Result<Option<Existing>, Stuck> {
    let asked = [name.to_owned()];
    let look = async || {
        let found = insist(containers, service, deployment, || containers.standing(&asked)).await?;
        found.map(|mut found| found.pop()).map_err(Stuck::Refused)
    };
    let Some(new) = look().await? else {
        return Ok(None);
    };
    let can_change_restart = insist(containers, service, deployment, || containers.can_change_restart())
        .await?
        .map_err(Stuck::Refused)?;
    for step in rollout::hold_steps(&new, &service.app_name, can_change_restart) {
        // Whether it worked is what the next look tells.
        let _ = insist(containers, service, deployment, || containers.step(&step)).await?;
    }

    look().await
}

/// What became of an old container on its way back.
#[derive(Default)]
struct Return {
    /// It could not be started.
    is_down: bool,
    /// What kept it from being what it was.
    troubles: Vec<String>,
}

/// Makes an old container what it was before the switch.
async fn bring_back(
    containers: &Containers,
    service: &Service,
    deployment: &Deployment,
    old: &Old,
    now: &Existing,
    log: &mut String,
) -> Result<Return, Stuck> {
    let label = without_stack(service, &old.name);
    let mut returned = Return::default();
    for step in rollout::return_steps(now, &service.app_name, &old.restart, old.running, old.paused) {
        let verb = step.args.first().map(String::as_str).unwrap_or_default();
        if verb == "pause" && returned.is_down {
            continue;
        }
        if matches!(verb, "start" | "pause") {
            log.push_str(&format!("▸ {}\n", step.title));
        }
        let Err(error) = insist(containers, service, deployment, || containers.step(&step)).await? else {
            if verb == "start"
                && !now.up
                && let Some(since) = old.stopped_at
            {
                let down = laravel::now().timestamp().duration_since(since).as_secs_f64().ceil();
                let limit = if old.answered_at.is_some() { " at most" } else { "" };
                log.push_str(&format!("  {label} was down for {:.0} s{limit}\n", down.max(1.0)));
            }
            continue;
        };
        let trouble = match verb {
            "start" => {
                returned.is_down = true;
                format!("{label} could not be started again: {error}")
            }
            "update" => format!("{label} does not start with the machine any more: {error}"),
            "pause" => format!("{label} was paused before and runs now: {error}"),
            _ => {
                log.push_str(&format!("! {label} could not be stopped: {error}\n"));
                continue;
            }
        };
        returned.troubles.push(deploys::sentences(&trouble, ""));
    }

    Ok(returned)
}

/// Finishes a deploy whose new containers are good: saves what it leaves, gives them the names
/// of the old ones, and ends the deployment. Every step is left out when it is done already, so any
/// process can go on with it from the row, as often as it takes.
pub async fn settle(hub: &Hub, deployment: &mut Deployment, mut log: String) -> laravel::Result<Way> {
    let Some(held) = held(deployment) else {
        return Ok(Way::Lost);
    };
    let service = Service::find_or_fail(deployment.service_id).await?;
    let containers = deploys::containers(&service, hub).await?;

    let mut is_good = false;
    let ending = match Box::pin(take_over(hub, &containers, &service, deployment, &held, &mut log)).await {
        Ok(None) => {
            is_good = true;
            if let Err(error) = image_updates::proven(deployment).await {
                tracing::error!(deployment = deployment.id, %error, "The images of an update still count as bad");
            }
            Ending {
                end: End::Succeeded,
                service_status: Some("running".into()),
                changed: None,
            }
        }
        Ok(Some(failed)) => Ending {
            end: failed,
            service_status: Some("failed".into()),
            changed: Some(true),
        },
        Err(stuck) => return let_go(deployment, held, &service, log, stuck).await,
    };

    let way = ended(deployment, ending, log).await?;
    if is_good
        && way == Way::Ended
        && let Err(error) = image_updates::tell(deployment, &service).await
    {
        tracing::warn!(service = service.id, %error, "Nobody was told of an update");
    }

    Ok(way)
}

/// New containers that went away or down between their proof and the end of the deploy.
#[derive(Default)]
struct Lost {
    /// Services whose new container is not there any more.
    gone: Vec<String>,
    /// Those whose new container was taken away because it doesn't run, and what there was before can.
    given_up: Vec<String>,
    /// What to say of each container that doesn't run, taken away or not.
    fallen: Vec<String>,
}

/// Looks once more whether the new containers run, before anything they replace goes for good: a
/// commit can go on long after it was cut off. One that is down is started again, and one that keeps
/// failing is watched. If it falls, or its check says that it is unwell, and there is something to go back
/// to, it goes instead of the old one. So does one that somebody paused, and a job that failed, which is
/// not run twice. One whose check has no answer yet was healthy at its proof.
async fn look_again(
    hub: &Hub,
    containers: &Containers,
    service: &Service,
    deployment: &Deployment,
    held: &Held,
    log: &mut String,
) -> Result<Lost, Stuck> {
    let look = async || {
        let ids: Vec<String> = held.new.iter().map(|new| new.id.clone()).collect();
        let made = insist(containers, service, deployment, || containers.standing(&ids)).await?;
        made.map_err(Stuck::Refused)
    };
    let unwell = |new: &New| format!("{} turned unhealthy after it was proven", new.service);
    let mut lost = Lost::default();
    let mut started = Vec::new();
    let mut fell = Vec::new();

    let made = look().await?;
    for new in &held.new {
        let Some(now) = made.iter().find(|container| container.id == new.id) else {
            lost.gone.push(new.service.clone());
            continue;
        };
        if new.is_good(now) {
            continue;
        }
        let why = if new.is_unwell(now) {
            unwell(new)
        } else if now.paused {
            format!("{} was paused after it was proven", new.service)
        } else if !now.up && new.runs_once(now) {
            format!("{} failed after it was proven", new.service)
        } else {
            Box::pin(make_way(containers, service, deployment, held, now, log)).await?;
            let Some(why) = Box::pin(start_again(hub, containers, service, deployment, new, now, log)).await? else {
                started.push(new);
                continue;
            };
            format!("{} went down after it was proven and {why}", new.service)
        };
        lost.fallen.push(why);
        fell.push(new);
    }
    if !started.is_empty() {
        // They stay up, which says nothing of their checks.
        let made = look().await?;
        for new in started {
            if made.iter().any(|now| now.id == new.id && new.is_unwell(now)) {
                lost.fallen.push(unwell(new));
                fell.push(new);
            }
        }
    }
    if !fell.is_empty() {
        lost.given_up = Box::pin(give_way(containers, service, deployment, held, &fell, log)).await?;
    }

    Ok(lost)
}

/// Removes the new containers that `fell` after their proof, each only if an old one that served before
/// can serve again then. Without that it stays as it is: a service with an unwell container has more
/// than one with none. Answers with the services of those it removed.
async fn give_way(
    containers: &Containers,
    service: &Service,
    deployment: &Deployment,
    held: &Held,
    fell: &[&New],
    log: &mut String,
) -> Result<Vec<String>, Stuck> {
    let name_of = |new: &New| format!("{}-{}", service.app_name, new.service);
    let standing = insist(containers, service, deployment, || {
        containers.stack_standing(&service.app_name)
    })
    .await?
    .map_err(Stuck::Refused)?;
    let as_it_stands = |new: &New| standing.iter().find(|container| container.id == new.id);
    // One that serves takes the place of the old one with its name, and of those it can't run beside.
    let good: Vec<(String, &Existing)> = held
        .new
        .iter()
        .filter(|new| fell.iter().all(|fallen| fallen.id != new.id))
        .filter_map(|new| Some((name_of(new), as_it_stands(new)?)))
        .collect();
    let is_replaced = |old: &Existing| {
        good.iter()
            .any(|(name, new)| old.name == *name || new.running && old.is_in_the_way_of(new))
    };

    let mut given_up = Vec::new();
    for new in fell {
        let Some(now) = as_it_stands(new) else {
            continue;
        };
        let name = name_of(new);
        let can_serve_again = |old: &Existing| {
            let before = held.old.iter().find(|held| held.id == old.id);
            let was_before_it = old.name == name || before.is_some() && old.is_in_the_way_of(now);
            // One that was down or crashed by then would leave the service with nothing.
            let did_serve = match before {
                Some(before) => before.up || before.paused || !before.stays && old.ended_well,
                None => old.up || old.paused || is_done(old),
            };
            old.id != new.id && was_before_it && did_serve && !is_replaced(old)
        };
        if !standing.iter().any(can_serve_again) {
            continue;
        }

        if let Ok(output) = containers.logs(&now.name, deploys::LAST_LINES).await
            && !output.trim().is_empty()
        {
            log.push_str(&format!("  The last lines of {}:\n", now.name));
            deploys::push_output(log, &output);
        }
        if let Err(error) = insist(containers, service, deployment, || containers.discard(&new.id)).await? {
            return Err(Stuck::Refused(error));
        }
        given_up.push(new.service.clone());
    }

    Ok(given_up)
}

/// Stops the old containers that `new` can't run beside. A machine that restarted may have brought them
/// back, where the engine can't keep them from it.
async fn make_way(
    containers: &Containers,
    service: &Service,
    deployment: &Deployment,
    held: &Held,
    new: &Existing,
    log: &mut String,
) -> Result<(), Stuck> {
    let standing = insist(containers, service, deployment, || {
        containers.stack_standing(&service.app_name)
    })
    .await?
    .map_err(Stuck::Refused)?;
    let is_old = |other: &&Existing| held.old.iter().any(|old| old.id == other.id);
    let in_the_way: Vec<&Existing> = standing
        .iter()
        .filter(is_old)
        .filter(|old| old.running && old.is_in_the_way_of(new))
        .collect();
    if in_the_way.is_empty() {
        return Ok(());
    }

    let can_change_restart = insist(containers, service, deployment, || containers.can_change_restart())
        .await?
        .map_err(Stuck::Refused)?;
    for old in &in_the_way {
        log.push_str(&format!(
            "▸ Stop the old {}, which runs again\n",
            without_stack(service, &old.name)
        ));
        for step in rollout::hold_steps(old, &service.app_name, can_change_restart) {
            // Whether it worked is what the next look tells.
            let _ = insist(containers, service, deployment, || containers.step(&step)).await?;
        }
    }
    let ids = in_the_way.iter().map(|old| old.id.clone()).collect();
    let mut standstill = Standstill::of(containers, &service.app_name).among(ids);
    loop {
        let moving = match standstill.moving().await {
            Ok(moving) => moving,
            Err(error) => {
                let look = machines::answer(containers.stack_containers(&service.app_name)).await;
                return Err(look.map_or_else(Stuck::Machine, |_| Stuck::Refused(error)));
            }
        };
        if moving.is_empty() {
            return Ok(());
        }
        for name in moving {
            let stop = rollout::stop_again(&name, &service.app_name);
            let _ = insist(containers, service, deployment, || containers.step(&stop)).await?;
        }
    }
}

/// Starts a proven container that is down, and watches it. Answers with why it doesn't run after that.
async fn start_again(
    hub: &Hub,
    containers: &Containers,
    service: &Service,
    deployment: &Deployment,
    new: &New,
    now: &Existing,
    log: &mut String,
) -> Result<Option<String>, Stuck> {
    log.push_str(&match now.up {
        true => format!(
            "▸ Check that {} stays up, which failed since it was proven\n",
            new.service
        ),
        false => format!("▸ Start {} again, which is down\n", new.service),
    });
    if now.stopping {
        // What refuses this refuses the start as well.
        let _ = insist(containers, service, deployment, || {
            containers.act(&new.id, ContainerAction::Stop)
        })
        .await?;
    }
    // Its engine starts one that keeps failing by itself.
    if !now.up
        && let Err(error) = insist(containers, service, deployment, || {
            containers.act(&new.id, ContainerAction::Start)
        })
        .await?
    {
        return Ok(Some(format!("could not be started again: {error}")));
    }

    let returned = [Returned {
        service: new.service.clone(),
        container: now.name.clone(),
        restart: now.restart.clone(),
        stays: new.stays,
    }];
    let watch = Duration::from_secs(hub.deploy_watch_seconds.into());
    let fallen = insist(containers, service, deployment, || {
        containers.stay_back(&service.app_name, &returned, watch)
    })
    .await?
    .map_err(Stuck::Refused)?;

    Ok(fallen
        .into_iter()
        .next()
        .map(|fallen| format!("doesn't stay up: it {}", fallen.reason)))
}

/// Answers with how the deploy ends when a new container is no longer there to take over, or doesn't
/// run any more.
async fn take_over(
    hub: &Hub,
    containers: &Containers,
    service: &Service,
    deployment: &Deployment,
    held: &Held,
    log: &mut String,
) -> Result<Option<End>, Stuck> {
    let mut lost = Box::pin(look_again(hub, containers, service, deployment, held, log)).await?;
    let look = || machines::answer(containers.stack_containers(&service.app_name));
    let before: Vec<Container> = look().await.map_err(Stuck::Machine)?;
    lost.gone.clear();
    for new in held.new.iter().filter(|new| !lost.given_up.contains(&new.service)) {
        let name = format!("{}-{}", service.app_name, new.service);
        match insist(containers, service, deployment, || containers.take_over(&name, &new.id)).await? {
            Ok(true) => {}
            Ok(false) => lost.gone.push(new.service.clone()),
            Err(error) => return Err(Stuck::Refused(error)),
        }
    }
    let gone = (!lost.gone.is_empty()).then(|| {
        format!(
            "The new container of {} is gone from the machine",
            lost.gone.join(" and of ")
        )
    });
    let reasons: Vec<String> = gone.into_iter().chain(lost.fallen).collect();
    let failed = |left: String| End::Failed {
        reason: reasons.join(". "),
        left,
        still_runs: false,
    };
    if !lost.gone.is_empty() || !lost.given_up.is_empty() {
        let missing = [lost.gone, lost.given_up].concat();
        let left = Box::pin(stand_in(hub, containers, service, deployment, held, &missing, log)).await?;
        return Ok(Some(failed(left)));
    }
    for name in &held.remove {
        if before.iter().any(|container| container.name == *name) {
            log.push_str(&format!("▸ Remove {name}, which the Compose file no longer lists\n"));
        }
        if let Err(error) = insist(containers, service, deployment, || containers.discard(name)).await? {
            return Err(Stuck::Refused(error));
        }
    }
    // Only now, because a new container could still fall while an old one was there, and what is saved
    // belongs to the version that runs in the end.
    deploys::keep(deployment).await.map_err(|_| Stuck::Lost)?;
    match &held.save {
        Some(Save::Rollback { replaces }) => {
            // Before the images it leaves can go from the machine.
            let images = insist(containers, service, deployment, || containers.images()).await?;
            if let Err(error) = image_updates::reject(service, deployment, &images.unwrap_or_default()).await {
                log.push_str(&format!(
                    "! The hub could not note what this goes back from, so an automatic update may install it again: \
                     {error}\n"
                ));
            }
            if let Err(error) = Box::pin(rollbacks::save(service, deployment, replaces, log)).await {
                log.push_str(&format!("! Its Compose file and variables were not saved: {error}\n"));
            }
        }
        Some(Save::Versions { changes }) => {
            if let Err(error) = Box::pin(image_updates::save_versions(service, changes, log)).await {
                log.push_str(&format!(
                    "! The new version was not saved in its Compose file: {error}\n"
                ));
            }
        }
        None => {}
    }
    match look().await {
        Ok(after) => rollbacks::tidy(containers, service, &before, &after, log).await,
        Err(error) => log.push_str(&format!("! Old images not removed: {error}\n")),
    }

    // Nothing was there to go back to.
    Ok((!reasons.is_empty()).then(|| failed(DEPLOY_AGAIN.to_owned())))
}

/// Starts every old container again that nothing took the place of. `missing` are the services whose
/// new container is gone. Answers with what that came to.
async fn stand_in(
    hub: &Hub,
    containers: &Containers,
    service: &Service,
    deployment: &Deployment,
    held: &Held,
    missing: &[String],
    log: &mut String,
) -> Result<String, Stuck> {
    let standing = insist(containers, service, deployment, || {
        containers.stack_standing(&service.app_name)
    })
    .await?
    .map_err(Stuck::Refused)?;
    let mut back = Vec::new();
    let mut troubles = Vec::new();
    // Old containers that something is said of already.
    let mut told: BTreeSet<String> = BTreeSet::new();
    for old in &held.old {
        let Some(now) = standing.iter().find(|container| container.id == old.id) else {
            continue;
        };
        let is_replaced = |other: &Existing| other.id != now.id && other.running && now.is_in_the_way_of(other);
        if standing.iter().any(is_replaced) {
            continue;
        }
        let returned = Box::pin(bring_back(containers, service, deployment, old, now, log)).await?;
        if old.running && !returned.is_down {
            back.push(old.clone());
        }
        if returned.is_down {
            told.insert(old.name.clone());
        }
        troubles.extend(returned.troubles);
    }
    let fallen = Box::pin(fallen_again(hub, containers, service, deployment, &back)).await?;
    let crashing = Box::pin(still_crashing(hub, containers, service, deployment, &back)).await?;
    let mut gone_again: BTreeSet<String> = crashing.iter().map(|old| old.id.clone()).collect();
    if !crashing.is_empty() {
        let crashing: Vec<String> = crashing
            .iter()
            .map(|old| without_stack(service, &old.name).to_owned())
            .collect();
        troubles.push(as_before(&crashing));
    }
    for (id, trouble) in fallen {
        gone_again.insert(id);
        troubles.push(trouble);
    }
    told.extend(back.iter().map(|old| old.name.clone()));
    back.retain(|old| !gone_again.contains(&old.id));
    // One that ran beside the new one never stopped.
    let never_stopped: Vec<&str> = missing
        .iter()
        .map(String::as_str)
        .filter(|missing| {
            let name = format!("{}-{missing}", service.app_name);
            standing
                .iter()
                .any(|container| container.name == name && container.up && held.old.iter().all(|old| old.name != name))
        })
        .collect();
    // What came back for one of them can be in the way of another's old one.
    let left_with_nothing: Vec<&str> = missing
        .iter()
        .map(String::as_str)
        .filter(|missing| {
            let name = format!("{}-{missing}", service.app_name);
            let had_to_run = match held.old.iter().find(|old| old.name == name) {
                Some(old) => old.stays,
                None => standing
                    .iter()
                    .any(|old| old.name == name && !old.paused && old.has_to_stay()),
            };
            had_to_run && !told.contains(&name) && !never_stopped.contains(missing)
        })
        .collect();
    if !left_with_nothing.is_empty() {
        troubles.push(format!("Nothing of {} runs.", left_with_nothing.join(" and of ")));
    }
    if !never_stopped.is_empty() {
        troubles.insert(
            0,
            format!("The old {} still runs.", never_stopped.join(" and the old ")),
        );
    }
    if !back.is_empty() {
        let back: Vec<&str> = back.iter().map(|old| without_stack(service, &old.name)).collect();
        troubles.insert(0, format!("The old {} runs again.", back.join(" and the old ")));
    }
    troubles.push(DEPLOY_AGAIN.to_owned());

    Ok(troubles.join(" "))
}

async fn ended(deployment: &mut Deployment, ending: Ending, log: String) -> laravel::Result<Way> {
    let ended = deploys::record_end(deploys::owned(deployment), deployment, ending, log).await?;

    Ok(if ended { Way::Ended } else { Way::Lost })
}

/// The service's machine in a sentence.
pub(crate) async fn machine_of(service: &Service) -> laravel::Result<String> {
    let server = Server::machine(service.server_id).await?;

    Ok(server.map_or_else(|| "This machine".to_owned(), |server| server.name))
}

/// Leaves the row to whoever tries again, with what was done so far in its log.
async fn let_go(
    deployment: &Deployment,
    mut held: Held,
    service: &Service,
    log: String,
    stuck: Stuck,
) -> laravel::Result<Way> {
    let machine = machine_of(service).await?;
    held.refusal = match &stuck {
        Stuck::Refused(error) => Some(deploys::sentences(error, "")),
        _ => None,
    };
    let (error, line) = match stuck {
        Stuck::Lost => return Ok(Way::Lost),
        Stuck::Machine(error) => (
            error,
            format!("▸ {machine} does not answer. The hub goes on as soon as it does."),
        ),
        Stuck::Refused(error) => (
            error,
            format!("▸ {machine} did not let the hub finish this. It tries again."),
        ),
    };
    held.since = held.since.or_else(|| Some(laravel::now().timestamp()));
    let log = tried_again(
        deployment.log.as_deref().unwrap_or_default(),
        log,
        &format!("  {error}\n{line}\n"),
        &line,
    );
    update!(deploys::owned(deployment) {
        log: Some(deploys::tail(&log)),
        held: json(&held).map_err(laravel::Error::msg)?,
        runner: None::<String>,
    })
    .await?;

    Ok(Way::LetGo)
}

/// The log of a way out that did not get through. It is tried every minute, so a line that stands in
/// the log `before` it is not said again, and neither is `why` when its last `line` is known.
fn tried_again(before: &str, log: String, why: &str, line: &str) -> String {
    let mut log = match log.strip_prefix(before) {
        Some(tried) if before.contains(line) => {
            let known: BTreeSet<&str> = before.lines().collect();
            let news = tried.lines().filter(|line| !known.contains(line));
            news.fold(before.to_owned(), |log, line| format!("{log}{line}\n"))
        }
        _ => log,
    };
    if !log.contains(line) {
        log.push_str(why);
    }

    log
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_held_reads_like_the_contract() {
        let held: Held = serde_json::from_str(
            r#"{"phase":"switch","status":"running","reason":null,"told":false,
                "old":[{"name":"wiki-db","id":"a","running":true,"restart":"always"}],
                "new":[{"service":"db","name":"next.wiki-db","id":"b"}],"remove":["wiki-old"],
                "save":{"kind":"versions","changes":[{"service":"db","from":"18.1","to":"18.2"}]}}"#,
        )
        .unwrap();

        assert_eq!(held.phase, Phase::Switch);
        assert!(!held.cancelled);
        assert!(matches!(&held.save, Some(Save::Versions { changes }) if changes[0].to == "18.2"));
        let json = serde_json::to_value(&held).unwrap();
        assert_eq!(json["save"]["kind"], "versions");
        let rollback = Save::Rollback { replaces: "ab".into() };
        assert_eq!(
            serde_json::to_string(&rollback).unwrap(),
            r#"{"kind":"rollback","replaces":"ab"}"#
        );
    }

    #[test]
    fn a_way_out_tried_every_minute_says_everything_once() {
        let line = "▸ nas does not answer.";
        let why = format!("  timed out\n{line}\n");
        let first = tried_again("▸ Stop db\n", "▸ Stop db\n▸ Put it back\n".into(), &why, line);
        assert_eq!(first, format!("▸ Stop db\n▸ Put it back\n{why}"));

        let same = tried_again(&first, format!("{first}▸ Put it back\n"), &why, line);
        assert_eq!(same, first);
        let further = tried_again(&first, format!("{first}▸ Put it back\n▸ Start db again\n"), &why, line);
        assert_eq!(further, format!("{first}▸ Start db again\n"));
    }

    #[test]
    fn a_version_is_what_stands_after_the_last_colon() {
        assert_eq!(tag_of("docker.io/library/postgres:18.1"), Some("18.1"));
        assert_eq!(tag_of("localhost:5000/app:2@sha256:ab"), Some("2"));
        assert_eq!(tag_of("localhost:5000/app"), None);
        assert_eq!(without_tag("localhost:5000/app:2@sha256:ab"), "localhost:5000/app");
        assert_eq!(without_tag("localhost:5000/app"), "localhost:5000/app");
    }

    #[test]
    fn a_service_goes_back_to_a_status_that_says_how_it_was() {
        assert_eq!(status_after("running", false), "running");
        assert_eq!(status_after("stopped", false), "stopped");
        assert_eq!(status_after("running", true), "failed");
        assert_eq!(status_after("updating", false), "failed");
        assert_eq!(status_after("new", true), "failed");
    }
}
