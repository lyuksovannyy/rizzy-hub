//! How a deploy replaces a stack's containers without giving up the ones that run before the new
//! ones are good. The new ones are made beside them under names of their own; whatever holds a
//! port or data they need is stopped, never removed, before they start.
//!
//! One rule about restarts: of an old container and a new one that share a port or data, at most
//! one has a restart policy other than `no` at any moment. A machine that reboots halfway then
//! starts one of them, never both. This module only plans; who runs the steps also decides when
//! the old containers go.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::compose::{Condition, Likeness, Role, Step};
use crate::containers::{bare_id, check_name};
use crate::health::Until;
use crate::{Container, Containers, Health, OpsError, Result, Runtime, Stack, StackService};

/// In front of a container's name while it waits for its deploy to succeed.
pub const NEXT: &str = "next.";
/// In front of the name of one that is only tried out.
pub const TRIAL: &str = "try.";

/// How often a container on trial is started again after a failure, when its own policy would.
pub(crate) const TRIAL_RESTARTS: i64 = 5;

/// Whether a container belongs to a deploy that has not succeeded yet.
pub fn is_on_trial(name: &str) -> bool {
    name.starts_with(NEXT) || name.starts_with(TRIAL)
}

/// A container a deploy finds or has made, as far as replacing it goes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Existing {
    pub id: String,
    pub name: String,
    pub image_id: String,
    /// A process of it may be at work: it runs, or its engine is about to start it again.
    pub running: bool,
    /// It runs at this moment, and not only between two crashes.
    pub up: bool,
    /// How often its engine started it again.
    pub restarts: i64,
    /// Its own check says so.
    pub unhealthy: bool,
    pub paused: bool,
    /// Somebody asked it to stop and its process is still there. It stays that way when the `stop`
    /// is killed: Podman starts it only after another one.
    pub stopping: bool,
    /// Nothing ever started it.
    pub fresh: bool,
    /// As `update --restart` takes it.
    pub restart: String,
    pub mounts: Vec<Mounted>,
    pub ports: Vec<HostPort>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mounted {
    pub kind: MountKind,
    /// The volume's name, or the path on the machine.
    pub source: String,
    pub target: String,
    pub writable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MountKind {
    Volume,
    /// A volume without a name belongs to its container and goes with it.
    Unnamed,
    Path,
}

/// A port of the machine that a container holds while it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostPort {
    address: String,
    port: u16,
    protocol: String,
}

impl HostPort {
    fn collides_with(&self, other: &Self) -> bool {
        let everywhere = |address: &str| matches!(address, "" | "0.0.0.0" | "::");

        self.port == other.port
            && self.protocol == other.protocol
            && (self.address == other.address || everywhere(&self.address) || everywhere(&other.address))
    }
}

impl Mounted {
    fn is_shared_with(&self, other: &Self) -> bool {
        let same = match (self.kind, other.kind) {
            (MountKind::Path, MountKind::Path) => {
                contains(&self.source, &other.source) || contains(&other.source, &self.source)
            }
            (MountKind::Path, _) | (_, MountKind::Path) => false,
            // A Compose file can name a volume by the ID it got when nobody named it.
            _ => self.source == other.source,
        };

        same && (self.writable || other.writable)
    }
}

/// Whether the folder `outer` is `inner` or has it somewhere inside.
fn contains(outer: &str, inner: &str) -> bool {
    let parts = |path: &str| -> Vec<String> {
        path.split('/')
            .filter(|part| !matches!(*part, "" | "."))
            .map(str::to_owned)
            .collect()
    };

    parts(inner).starts_with(&parts(outer))
}

impl Existing {
    /// Whether the two can't run at once: they share a port of the machine, or data one of them
    /// writes.
    pub fn is_in_the_way_of(&self, new: &Self) -> bool {
        let same_port = self
            .ports
            .iter()
            .any(|ours| new.ports.iter().any(|theirs| ours.collides_with(theirs)));

        same_port
            || self
                .mounts
                .iter()
                .any(|ours| new.mounts.iter().any(|theirs| ours.is_shared_with(theirs)))
    }

    /// The volumes that nobody gave a name, and that go with it unless another container has them too.
    pub fn unnamed_volumes(&self) -> impl Iterator<Item = &Mounted> {
        self.mounts.iter().filter(|mount| mount.kind == MountKind::Unnamed)
    }

    /// `is_to_stay` for a container whose Compose file nobody has at hand.
    pub fn has_to_stay(&self) -> bool {
        match self.restart.as_str() {
            "no" => false,
            policy => !(policy.starts_with("on-failure") && self.ports.is_empty()),
        }
    }

    /// Reads what `inspect --type container` printed.
    fn parse(json: &str, runtime: Runtime) -> std::result::Result<Vec<Self>, serde_json::Error> {
        let raw: Vec<Raw> = serde_json::from_str(json)?;

        Ok(raw.into_iter().map(|raw| Self::read(raw, runtime)).collect())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Raw {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    image: String,
    #[serde(default)]
    state: RawState,
    #[serde(default)]
    restart_count: u32,
    #[serde(default)]
    host_config: RawHostConfig,
    #[serde(default)]
    mounts: Option<Vec<RawMount>>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct RawState {
    status: String,
    running: bool,
    exit_code: i64,
    /// Podman's.
    stopped_by_user: bool,
    health: Option<RawHealth>,
    /// Older Podman's word for it.
    healthcheck: Option<RawHealth>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct RawHealth {
    status: String,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct RawHostConfig {
    restart_policy: RawRestart,
    port_bindings: Option<BTreeMap<String, Option<Vec<RawBinding>>>>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct RawRestart {
    name: String,
    maximum_retry_count: u32,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct RawBinding {
    host_ip: String,
    host_port: String,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct RawMount {
    #[serde(rename = "Type")]
    kind: String,
    name: String,
    source: String,
    destination: String,
    #[serde(rename = "RW")]
    writable: bool,
}

impl Existing {
    fn read(raw: Raw, runtime: Runtime) -> Self {
        let policy = raw.host_config.restart_policy;
        let restart = match (policy.name.as_str(), policy.maximum_retry_count) {
            ("", _) => "no".to_owned(),
            (name, 0) => name.to_owned(),
            (name, times) => format!("{name}:{times}"),
        };
        let is_tried_again = match policy.name.as_str() {
            "always" | "unless-stopped" => true,
            "on-failure" => {
                let times = policy.maximum_retry_count;
                raw.state.exit_code != 0 && (times == 0 || raw.restart_count < times)
            }
            _ => false,
        };
        let comes_back = is_tried_again
            && matches!(raw.state.status.as_str(), "exited" | "stopped")
            && !raw.state.stopped_by_user
            && !runtime.says_restarting();
        let paused = raw.state.status == "paused";
        let stopping = raw.state.status == "stopping";
        let health = raw.state.health.or(raw.state.healthcheck).unwrap_or_default();

        Self {
            id: raw.id,
            name: raw.name.trim_start_matches('/').to_owned(),
            image_id: bare_id(&raw.image),
            running: raw.state.running || paused || stopping || raw.state.status == "restarting" || comes_back,
            up: raw.state.running && !paused && !stopping && raw.state.status != "restarting",
            restarts: raw.restart_count.into(),
            unhealthy: health.status == "unhealthy",
            paused,
            stopping,
            fresh: raw.restart_count == 0 && matches!(raw.state.status.as_str(), "created" | "configured"),
            restart,
            mounts: raw
                .mounts
                .unwrap_or_default()
                .into_iter()
                .filter_map(Mounted::read)
                .collect(),
            ports: raw
                .host_config
                .port_bindings
                .unwrap_or_default()
                .into_iter()
                .flat_map(|(inside, bindings)| {
                    let protocol = inside
                        .split_once('/')
                        .map_or("tcp", |(_, protocol)| protocol)
                        .to_owned();
                    bindings.unwrap_or_default().into_iter().filter_map(move |binding| {
                        Some(HostPort {
                            // Docker leaves a port it is to pick empty, and that one is always free.
                            port: binding.host_port.parse().ok().filter(|port| *port > 0)?,
                            address: binding.host_ip,
                            protocol: protocol.clone(),
                        })
                    })
                })
                .collect(),
        }
    }
}

impl Mounted {
    fn read(raw: RawMount) -> Option<Self> {
        let unnamed = raw.name.len() == 64 && raw.name.bytes().all(|byte| byte.is_ascii_hexdigit());
        let (kind, source) = match raw.kind.as_str() {
            "volume" if unnamed => (MountKind::Unnamed, raw.name),
            "volume" => (MountKind::Volume, raw.name),
            "bind" => (MountKind::Path, raw.source),
            _ => return None,
        };

        Some(Self {
            kind,
            source,
            target: raw.destination,
            writable: raw.writable,
        })
    }
}

/// What a good deploy left running for one service.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Placed {
    pub id: String,
    /// `Stack::settings_of` when it was made.
    pub settings: serde_json::Value,
}

pub type Placement = BTreeMap<String, Placed>;

/// What decides which services a deploy changes.
pub struct Known<'a> {
    /// The stack's containers as they are.
    pub old: &'a [Existing],
    /// What the deploy they are from left.
    pub placed: &'a Placement,
    /// The ID behind each of `Stack::image_references`.
    pub images: &'a BTreeMap<String, String>,
    /// Changes exactly these and compares nothing.
    pub only: Option<&'a BTreeSet<String>>,
}

/// What a deploy does with each service of a stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rollout {
    /// Left alone: their containers go on running.
    pub unchanged: Vec<String>,
    /// In the order they start.
    pub changes: Vec<Change>,
    /// Containers of services the file no longer lists.
    pub dropped: Vec<String>,
    /// What is left alone and can't resolve these names of the hub, because they are newer than it.
    pub unheard: BTreeMap<String, BTreeSet<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub service: String,
    /// The old container has to stop before the new one starts: they would share a port of the
    /// machine or data, or the work is to be done once.
    pub exclusive: bool,
    pub rehearsal: Rehearsal,
    /// The hub's names that lead elsewhere since the old container was made, when nothing but them
    /// asks for a new one.
    pub misled_by: BTreeSet<String>,
}

/// Whether a new container is tried out, out of reach of its neighbours, before anything stops.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rehearsal {
    Wanted,
    /// It can't be, or nothing runs that it could protect.
    None,
    /// Its neighbours are not the ones it will have: "db changes too".
    Skipped(String),
}

/// One service's turn in the switch from the old containers to the new ones.
#[derive(Debug, Clone)]
pub struct Turn {
    pub service: String,
    /// The new one, which starts here.
    pub container: String,
    /// The old ones that have to stop for it, as they were.
    pub aside: Vec<Existing>,
    /// Until what it depends on is there.
    pub waits: Vec<Step>,
    /// A trial that had to wait for the neighbours that change with it, for one that starts beside
    /// the old container: its neighbours reach both as soon as it runs.
    pub trial: Option<Trial>,
    /// Stops what is in the way and keeps it stopped through a reboot.
    pub hold: Vec<Step>,
    /// Starts the new one and waits for its check.
    pub start: Vec<Step>,
}

impl Rollout {
    pub fn plan(stack: &Stack, known: &Known<'_>) -> Self {
        let old = |service: &str| {
            let name = stack.container_name(service);
            known.old.iter().find(|container| container.name == name)
        };
        let mut unheard = BTreeMap::new();
        let mut misled: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut is_unchanged = |service: &StackService| {
            if let Some(only) = known.only {
                return !only.contains(&service.name);
            }
            let (Some(old), Some(placed)) = (old(&service.name), known.placed.get(&service.name)) else {
                return false;
            };

            // One that crashes or is unwell is what a redeploy is asked for.
            let is_good = old.up
                && !old.unhealthy
                && old.id == placed.id
                && known.images.get(service.image_to_run()) == Some(&old.image_id);
            if !is_good {
                return false;
            }
            match stack.likeness(&service.name, &placed.settings) {
                Likeness::Same { newer } => {
                    if !newer.is_empty() {
                        unheard.insert(service.name.clone(), newer);
                    }
                    true
                }
                Likeness::Misled { names } => {
                    misled.insert(service.name.clone(), names);
                    false
                }
                Likeness::Other => false,
            }
        };
        let (unchanged, changed): (Vec<&StackService>, Vec<&StackService>) =
            stack.services.iter().partition(|service| is_unchanged(service));
        let added = stack
            .services
            .iter()
            .find(|service| old(&service.name).is_none())
            .map(|service| service.name.as_str());

        let changes = changed
            .iter()
            .map(|service| Change {
                service: service.name.clone(),
                exclusive: is_one_shot(stack, service) || writes(service) || has_fixed_port(service),
                rehearsal: match service
                    .depends_on
                    .iter()
                    .find(|dependency| changed.iter().any(|other| other.name == dependency.service))
                {
                    _ if is_one_shot(stack, service) || writes(service) => Rehearsal::None,
                    _ if !old(&service.name).is_some_and(|old| old.running) => Rehearsal::None,
                    Some(dependency) => Rehearsal::Skipped(format!("{} changes too", dependency.service)),
                    None => match added {
                        Some(added) => Rehearsal::Skipped(format!("{added} is new")),
                        None => Rehearsal::Wanted,
                    },
                },
                misled_by: misled.remove(&service.name).unwrap_or_default(),
            })
            .collect();
        let wanted: BTreeSet<String> = stack.services.iter().map(|s| stack.container_name(&s.name)).collect();

        Self {
            unchanged: unchanged.iter().map(|service| service.name.clone()).collect(),
            changes,
            dropped: known
                .old
                .iter()
                .map(|container| container.name.clone())
                .filter(|name| !wanted.contains(name) && !is_on_trial(name))
                .collect(),
            unheard,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.changes.is_empty() && self.dropped.is_empty()
    }

    fn changes(&self, service: &str) -> bool {
        self.changes.iter().any(|change| change.service == service)
    }

    /// The container that runs a service once the deploy has switched, by the name it has until then.
    pub fn container_of(&self, stack: &Stack, service: &str) -> String {
        let name = stack.container_name(service);
        if self.changes(service) {
            format!("{NEXT}{name}")
        } else {
            name
        }
    }

    /// The new containers by service.
    pub fn new_containers(&self, stack: &Stack) -> BTreeMap<String, String> {
        self.changes
            .iter()
            .map(|change| (change.service.clone(), self.container_of(stack, &change.service)))
            .collect()
    }

    /// Makes the new container of a service without starting it. Until its turn comes nothing
    /// starts it, not even a reboot, where the engine lets its policy be changed then.
    pub fn create_step(&self, stack: &Stack, service: &str, can_change_restart: bool) -> Option<Step> {
        let service = stack.services.iter().find(|s| s.name == service)?;
        let restart = match can_change_restart {
            true => "no",
            false => stack.runtime.restart_policy(&service.restart),
        };
        let args = stack.container_args(
            &["create"],
            service,
            Role {
                name: &self.container_of(stack, &service.name),
                alias: &service.name,
                restart,
                publishes: true,
            },
        );

        Some(Step::new(format!("Create {}", service.name), args).with_env(service.env.clone()))
    }

    /// The turns of the changed services, in the order they start. `old` and `new` are the
    /// containers as they are once every new one is made.
    pub fn turns(&self, stack: &Stack, old: &[Existing], new: &[Existing], can_change_restart: bool) -> Vec<Turn> {
        let kept: BTreeSet<String> = self.unchanged.iter().map(|name| stack.container_name(name)).collect();
        let replaceable: Vec<&Existing> = old.iter().filter(|container| !kept.contains(&container.name)).collect();
        let mut held: BTreeSet<&str> = BTreeSet::new();
        let mut waited: BTreeSet<(&str, Until)> = BTreeSet::new();
        let mut turns = Vec::new();

        for (place, change) in self.changes.iter().enumerate() {
            let Some(service) = stack.services.iter().find(|s| s.name == change.service) else {
                continue;
            };
            let container = self.container_of(stack, &service.name);
            let own = stack.container_name(&service.name);
            let made = new.iter().find(|new| new.name == container);
            let aside: Vec<&Existing> = replaceable
                .iter()
                .copied()
                .filter(|old| !held.contains(old.name.as_str()))
                .filter(|old| {
                    change.exclusive && old.name == own || made.is_some_and(|made| old.is_in_the_way_of(made))
                })
                .collect();
            held.extend(aside.iter().map(|old| old.name.as_str()));

            let waits = service
                .depends_on
                .iter()
                .filter_map(|dependency| {
                    let until = match dependency.condition {
                        Condition::ServiceStarted => return None,
                        Condition::ServiceHealthy => Until::Healthy,
                        Condition::ServiceCompletedSuccessfully => Until::Finished,
                    };
                    waited
                        .insert((&dependency.service, until))
                        .then(|| self.wait(stack, &dependency.service, until))
                })
                .collect();

            let mut start = Vec::new();
            if can_change_restart {
                let policy = stack.runtime.restart_policy(&service.restart);
                start.extend((policy != "no").then(|| restart_step(&service.name, &container, policy)));
            }
            start.push(start_step(&format!("Start {}", service.name), &container));
            // One that asks a service whose turn is yet to come would wait in vain for a neighbour
            // that isn't there. The last waits see to it then.
            let later_ones_answer = self.changes[place + 1..].iter().all(|later| {
                let name = stack.container_name(&later.service);
                !held.contains(name.as_str()) && old.iter().any(|old| old.name == name && old.running)
            });
            if later_ones_answer && has_check(service) {
                start.push(self.wait(stack, &service.name, Until::Healthy));
            }
            let is_untried = !change.exclusive && matches!(change.rehearsal, Rehearsal::Skipped(_));

            turns.push(Turn {
                service: service.name.clone(),
                hold: aside
                    .iter()
                    .flat_map(|old| hold_steps(old, &stack.name, can_change_restart))
                    .collect(),
                aside: aside.into_iter().cloned().collect(),
                container,
                waits,
                trial: (is_untried && later_ones_answer)
                    .then(|| Trial::of(stack, &service.name))
                    .flatten(),
                start,
            });
        }

        turns
    }

    /// A deploy has succeeded only once every new service with a check of its own is healthy,
    /// including one already waited for: it may have turned unhealthy since. And once every new job
    /// is through that only services which stay as they are would wait for.
    pub fn last_waits(&self, stack: &Stack) -> Vec<Step> {
        stack
            .services
            .iter()
            .filter(|service| self.changes(&service.name))
            .filter_map(|service| {
                let mut dependents = finish_dependents(stack, &service.name).peekable();
                if dependents.peek().is_none() {
                    return has_check(service).then(|| self.wait(stack, &service.name, Until::Healthy));
                }
                let was_waited_for = dependents.any(|dependent| self.changes(&dependent.name));

                (!was_waited_for).then(|| self.wait(stack, &service.name, Until::Finished))
            })
            .collect()
    }

    fn wait(&self, stack: &Stack, service: &str, until: Until) -> Step {
        Step::wait(stack.wait_for(service, self.container_of(stack, service), until))
    }
}

/// A try of a service's new version beside the old one: without its ports, and under an alias
/// none of its neighbours asks for.
#[derive(Debug, Clone)]
pub struct Trial {
    pub container: String,
    pub start: Step,
    /// Without a check of its own it only has to stay up.
    pub check: Option<Step>,
}

impl Trial {
    pub fn of(stack: &Stack, service: &str) -> Option<Self> {
        let service = stack.services.iter().find(|s| s.name == service)?;
        let container = format!("{TRIAL}{}", stack.container_name(&service.name));
        let restart = match service.restart.as_str() {
            "no" => "no".to_owned(),
            _ => format!("on-failure:{TRIAL_RESTARTS}"),
        };
        let args = stack.container_args(
            &["run", "--detach"],
            service,
            Role {
                name: &container,
                alias: &format!("try-{}", service.name),
                restart: &restart,
                publishes: false,
            },
        );

        Some(Self {
            start: Step::new(format!("Try {} out beside the old one", service.name), args)
                .with_env(service.env.clone()),
            check: has_check(service)
                .then(|| Step::wait(stack.wait_for(&service.name, container.clone(), Until::Healthy))),
            container,
        })
    }
}

fn has_check(service: &StackService) -> bool {
    matches!(service.health, Some(Health::Check(_)))
}

/// Whether a service does its work once and ends.
pub fn is_one_shot(stack: &Stack, service: &StackService) -> bool {
    service.restart == "no" || finish_dependents(stack, &service.name).next().is_some()
}

/// The services that start only once this one has finished.
fn finish_dependents<'a>(stack: &'a Stack, service: &'a str) -> impl Iterator<Item = &'a StackService> {
    stack.services.iter().filter(move |other| {
        other.depends_on.iter().any(|dependency| {
            dependency.service == service && dependency.condition == Condition::ServiceCompletedSuccessfully
        })
    })
}

/// Whether a service that ends with code 0 is down, and not done: one that restarts only after a
/// failure may be a job, unless it publishes a port.
pub fn is_to_stay(stack: &Stack, service: &StackService) -> bool {
    !is_one_shot(stack, service) && !(service.restart.starts_with("on-failure") && service.ports.is_empty())
}

/// Whether a service can write to data that outlives its container.
pub fn writes(service: &StackService) -> bool {
    service.mounts.iter().any(|mount| {
        let mut parts = mount.splitn(3, ':');
        let (_, target, options) = (parts.next(), parts.next(), parts.next());

        target.is_some() && !options.is_some_and(|options| options.split(',').any(|option| option == "ro"))
    })
}

fn has_fixed_port(service: &StackService) -> bool {
    service.ports.iter().any(|port| {
        let mapping = port.split('/').next().unwrap_or_default();
        // An IPv6 address has colons of its own.
        let (address, mapping) = mapping.rsplit_once(']').unwrap_or(("", mapping));
        let mapping = mapping
            .strip_prefix(':')
            .filter(|_| !address.is_empty())
            .unwrap_or(mapping);

        mapping
            .rsplit_once(':')
            .is_some_and(|(outside, _)| !outside.is_empty() && !outside.ends_with(':'))
    })
}

/// Stops a container and keeps it stopped through a reboot. `old` may be from a moment between two
/// tries, so one that has ended is stopped all the same if its engine could start it. The policy goes
/// second: Podman can't change that of a container whose process ends at the same moment, which one
/// that keeps failing does all the time. So whoever runs these looks afterwards (`Standstill`).
pub fn hold_steps(old: &Existing, stack: &str, can_change_restart: bool) -> Vec<Step> {
    let label = old_one(&old.name, stack);
    let mut steps = Vec::new();
    if old.paused {
        // Podman can't stop a paused one.
        steps.push(Step::new(
            format!("Wake {label}"),
            vec!["unpause".into(), old.name.clone()],
        ));
    }
    if old.running || old.restart != "no" && !old.fresh {
        steps.push(stop_step(&label, &old.name));
    }
    if can_change_restart && old.restart != "no" {
        steps.push(restart_step(&label, &old.name, "no"));
    }

    steps
}

/// What a step's title calls an old container.
fn old_one(container: &str, stack: &str) -> String {
    let service = container
        .strip_prefix(stack)
        .and_then(|rest| rest.strip_prefix('-'))
        .unwrap_or(container);

    format!("the old {service}")
}

fn restart_step(what: &str, container: &str, policy: &str) -> Step {
    let title = match policy {
        "no" => format!("Keep {what} stopped"),
        _ => format!("Let {what} start with the machine"),
    };

    Step::new(
        title,
        ["update", "--restart", policy, container].map(str::to_owned).to_vec(),
    )
}

fn stop_step(what: &str, container: &str) -> Step {
    Step::new(format!("Stop {what}"), vec!["stop".into(), container.to_owned()])
}

/// One more stop of an old container that started again after its first.
pub fn stop_again(container: &str, stack: &str) -> Step {
    stop_step(&old_one(container, stack), container)
}

fn start_step(title: &str, container: &str) -> Step {
    Step::new(title, vec!["start".into(), container.to_owned()])
}

/// What brings an old container back to how it was. `now` is how it stands.
pub fn return_steps(now: &Existing, stack: &str, restart: &str, was_running: bool, was_paused: bool) -> Vec<Step> {
    let label = old_one(&now.name, stack);
    let mut steps = Vec::new();
    if now.stopping {
        steps.push(stop_step(&label, &now.name));
    }
    if now.restart != restart {
        steps.push(restart_step(&label, &now.name, restart));
    }
    // One that is still paused was never woken.
    if was_running && !now.paused {
        // Harmless on one that never stopped.
        steps.push(start_step(&format!("Start {label} again"), &now.name));
        if was_paused {
            steps.push(Step::new(
                format!("Pause {label} again"),
                vec!["pause".into(), now.name.clone()],
            ));
        }
    }

    steps
}

impl Containers {
    /// The containers of a stack as they stand.
    pub async fn stack_standing(&self, stack: &str) -> Result<Vec<Existing>> {
        let listed = self.stack_containers(stack).await?;
        let names: Vec<String> = listed.iter().map(|container| container.name.clone()).collect();
        let mut found = self.standing(&names).await?;
        // `inspect` can't tell the moments a crashing one runs from the life of a good one.
        for container in &mut found {
            let is_crashing = |listed: &&Container| listed.id == container.id && listed.condition() == "restarting";
            container.up &= !listed.iter().any(|listed| is_crashing(&listed));
        }

        Ok(found)
    }

    /// These containers as they stand; one that is gone is left out.
    pub async fn standing(&self, names: &[String]) -> Result<Vec<Existing>> {
        if names.is_empty() {
            return Ok(Vec::new());
        }
        names.iter().try_for_each(|name| check_name(name))?;
        let mut args = vec!["inspect", "--type", "container"];
        args.extend(names.iter().map(String::as_str));

        let output = self.exec(&args).await?;
        let complaint = String::from_utf8_lossy(&output.stderr);
        // Both engines print what they found before they complain about the rest.
        if !output.status.success() && !self.runtime().no_such_container(&complaint) {
            return Err(OpsError::Failed {
                program: self.runtime().program().into(),
                stderr: complaint.trim().to_owned(),
            });
        }

        let found = String::from_utf8_lossy(&output.stdout);
        let found = if found.trim().is_empty() { "[]" } else { &found };
        Existing::parse(found, self.runtime()).map_err(|error| OpsError::Parse {
            program: format!("{} inspect", self.runtime().program()),
            message: error.to_string(),
        })
    }

    /// The ID behind each image reference the machine has.
    pub async fn image_ids(&self, references: &[String]) -> Result<BTreeMap<String, String>> {
        let mut ids = BTreeMap::new();
        for reference in references {
            match self.run(&["image", "inspect", "--format", "{{.Id}}", reference]).await {
                Ok(id) => {
                    ids.insert(reference.clone(), bare_id(id.trim()));
                }
                Err(OpsError::Failed { stderr, .. }) if self.runtime().no_such_image(&stderr) => {}
                Err(error) => return Err(error),
            }
        }

        Ok(ids)
    }

    /// Whether the machine's engine can change a container's restart policy.
    pub async fn can_change_restart(&self) -> Result<bool> {
        if !self.runtime().may_lack_restart_changes() {
            return Ok(true);
        }

        Ok(self.runtime().can_change_restart(&self.version().await?))
    }

    /// Removes a container and its unnamed volumes. One that is gone already is fine.
    pub async fn discard(&self, name: &str) -> Result<()> {
        check_name(name)?;
        match self.run(&["rm", "--force", "--volumes", name]).await {
            Ok(_) => Ok(()),
            Err(OpsError::Failed { stderr, .. }) if self.runtime().no_such_container(&stderr) => Ok(()),
            Err(error) => Err(error),
        }
    }

    pub async fn rename(&self, container: &str, name: &str) -> Result<()> {
        check_name(container)?;
        check_name(name)?;

        self.run(&["rename", container, name]).await.map(drop)
    }

    /// Gives the container with this ID the `name`, and removes what had it before. Can be asked
    /// again after it was cut off anywhere. Answers false when that container is gone.
    pub async fn take_over(&self, name: &str, id: &str) -> Result<bool> {
        let found = self.standing(&[id.to_owned(), name.to_owned()]).await?;
        match found.iter().find(|container| container.id == id) {
            None => return Ok(false),
            Some(new) if new.name == name => return Ok(true),
            Some(_) => {}
        }
        if found.iter().any(|container| container.name == name) {
            self.discard(name).await?;
        }
        self.rename(id, name).await?;

        Ok(true)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// What the engine of a test's machine has.
    #[derive(Default)]
    struct Machine {
        containers: BTreeMap<String, Existing>,
    }

    fn argument<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
        args.windows(2)
            .find(|pair| pair[0] == flag)
            .map(|pair| pair[1].as_str())
    }

    fn arguments<'a>(args: &'a [String], flag: &'a str) -> impl Iterator<Item = &'a str> {
        args.windows(2)
            .filter(move |pair| pair[0] == flag)
            .map(|pair| pair[1].as_str())
    }

    fn mounted(mount: &str) -> Mounted {
        let parts: Vec<&str> = mount.splitn(3, ':').collect();
        let (kind, source, target) = match parts[..] {
            [source, target, ..] if source.len() == 64 => (MountKind::Unnamed, source.to_owned(), target),
            [target] => (MountKind::Unnamed, "f".repeat(64), target),
            [source, target, ..] if source.starts_with('/') => (MountKind::Path, source.to_owned(), target),
            [source, target, ..] => (MountKind::Volume, source.to_owned(), target),
            [] => unreachable!(),
        };
        Mounted {
            kind,
            source,
            target: target.to_owned(),
            writable: parts.get(2) != Some(&"ro"),
        }
    }

    fn host_port(spec: &str) -> HostPort {
        HostPort {
            address: String::new(),
            port: spec.split(':').next().unwrap().parse().unwrap(),
            protocol: "tcp".into(),
        }
    }

    impl Machine {
        fn run(&mut self, step: &Step) {
            let Some(verb) = step.args.first() else { return };
            let last = step.args.last().unwrap();
            match verb.as_str() {
                "create" => {
                    let name = argument(&step.args, "--name").unwrap().to_owned();
                    let container = Existing {
                        id: format!("id-of-{name}-{}", self.containers.len()),
                        name: name.clone(),
                        image_id: "new".into(),
                        restart: argument(&step.args, "--restart").unwrap().to_owned(),
                        mounts: arguments(&step.args, "--volume").map(mounted).collect(),
                        ports: arguments(&step.args, "--publish").map(host_port).collect(),
                        fresh: true,
                        ..Existing::default()
                    };
                    assert!(
                        self.containers.insert(name.clone(), container).is_none(),
                        "{name} is there"
                    );
                }
                "start" | "stop" => {
                    let container = self.containers.get_mut(last).unwrap();
                    container.running = verb == "start";
                    container.up = container.running;
                    container.fresh &= verb == "stop";
                }
                "update" => self.containers.get_mut(last).unwrap().restart = step.args[2].clone(),
                "network" | "volume" | "pull" | "build" => {}
                other => panic!("{other}"),
            }
        }

        fn all(&self) -> Vec<Existing> {
            self.containers.values().cloned().collect()
        }

        fn named(&self, names: &BTreeSet<String>) -> Vec<Existing> {
            self.all().into_iter().filter(|c| names.contains(&c.name)).collect()
        }

        fn get(&self, name: &str) -> &Existing {
            &self.containers[name]
        }

        /// A deploy that works, from the first step to the renaming.
        fn deploy(&mut self, stack: &Stack) {
            let old = self.all();
            let rollout = plan(stack, &old);
            let (steps, _) = switch(self, stack, &rollout, &old);
            steps.iter().for_each(|step| self.run(step));
            for (service, next) in rollout.new_containers(stack) {
                let mut container = self.containers.remove(&next).unwrap();
                container.name = stack.container_name(&service);
                self.containers.insert(container.name.clone(), container);
            }
            for name in rollout.dropped {
                self.containers.remove(&name);
            }
        }
    }

    fn stack(yaml: &str) -> Stack {
        Stack::parse("s", yaml, &BTreeMap::new()).unwrap()
    }

    fn plan(stack: &Stack, old: &[Existing]) -> Rollout {
        Rollout::plan(
            stack,
            &Known {
                old,
                placed: &Placement::new(),
                images: &BTreeMap::new(),
                only: None,
            },
        )
    }

    /// Makes the new containers and answers the steps of the switch, and the turns they are from.
    fn switch(machine: &mut Machine, stack: &Stack, rollout: &Rollout, old: &[Existing]) -> (Vec<Step>, Vec<Turn>) {
        for change in &rollout.changes {
            let step = rollout.create_step(stack, &change.service, true).unwrap();
            machine.run(&step);
        }
        let new = machine.named(&rollout.new_containers(stack).into_values().collect());
        let turns = rollout.turns(stack, old, &new, true);
        let steps = turns
            .iter()
            .flat_map(|turn| [&turn.waits, &turn.hold, &turn.start])
            .flatten()
            .cloned()
            .collect();

        (steps, turns)
    }

    /// Every step of a deploy but the renaming, for a machine that has these containers.
    pub(crate) fn steps_of(stack: &Stack, old: &[Existing]) -> Vec<Step> {
        let rollout = plan(stack, old);
        let creates = rollout
            .changes
            .iter()
            .filter_map(|change| rollout.create_step(stack, &change.service, true));
        let mut steps = stack.prepare_steps();
        steps.extend(creates);
        let mut machine = Machine::default();
        steps.extend(switch(&mut machine, stack, &rollout, old).0);
        steps.extend(rollout.last_waits(stack));
        steps
    }

    /// Deploys `before`, then takes the switch to `after` step by step: whenever the machine
    /// loses its power, it must not start an old and a new container that share something, and
    /// two of them must never run at once.
    fn never_both(before: &str, after: &str) -> Vec<String> {
        let mut machine = Machine::default();
        machine.deploy(&stack(before));
        let old = machine.all();
        let stack = stack(after);
        let rollout = plan(&stack, &old);
        let (steps, turns) = switch(&mut machine, &stack, &rollout, &old);
        let mut titles = Vec::new();

        for step in &steps {
            machine.run(step);
            titles.push(step.title.clone());
            for new in machine.all().iter().filter(|c| is_on_trial(&c.name)) {
                for old in machine.all().iter().filter(|c| !is_on_trial(&c.name)) {
                    if !old.is_in_the_way_of(new) {
                        continue;
                    }
                    let after = &step.title;
                    assert!(old.restart == "no" || new.restart == "no", "{after}: {old:?} {new:?}");
                    assert!(!(old.running && new.running), "{after}: {old:?} {new:?}");
                }
            }
        }

        // Back again: every old one is as it was.
        for name in rollout.new_containers(&stack).values() {
            machine.containers.remove(name);
        }
        for was in turns.iter().flat_map(|turn| &turn.aside) {
            for step in return_steps(machine.get(&was.name), "s", &was.restart, was.running, was.paused) {
                machine.run(&step);
            }
        }
        assert_eq!(machine.all(), old);

        titles
    }

    const DATA: &str = "\nvolumes: {data: {}, other: {}}";

    #[test]
    fn a_new_container_without_a_port_or_data_starts_beside_the_old_one() {
        let titles = never_both("services: {web: {image: 'x:1'}}", "services: {web: {image: 'x:2'}}");

        assert_eq!(titles, ["Let web start with the machine", "Start web"]);
    }

    #[test]
    fn a_port_or_data_makes_the_old_one_stop_first() {
        for part in ["ports: ['80:80']", "volumes: ['data:/d']", "volumes: ['/srv/d:/d']"] {
            let of = |tag: u8| format!("services: {{web: {{image: 'x:{tag}', {part}}}}}{DATA}");
            assert_eq!(
                never_both(&of(1), &of(2)),
                [
                    "Stop the old web",
                    "Keep the old web stopped",
                    "Let web start with the machine",
                    "Start web"
                ],
                "{part}"
            );
        }
        for part in ["ports: [{target: 80}]", "volumes: ['data:/d:ro']", "volumes: ['/d']"] {
            let stack = stack(&format!("services: {{web: {{image: x, {part}}}}}{DATA}"));
            assert!(!plan(&stack, &[]).changes[0].exclusive, "{part}");
        }
    }

    #[test]
    fn whatever_holds_what_a_new_one_needs_stops_first() {
        let unnamed = "ab".repeat(32);
        let moved = [
            // The service got another name.
            (
                "services: {db: {image: x, volumes: ['data:/d']}, web: {image: x, depends_on: [db]}}",
                "services: {postgres: {image: x, volumes: ['data:/d']}, web: {image: x, depends_on: [postgres]}}",
                "Stop the old db",
            ),
            // The volume went to a service that starts before the one that had it.
            (
                "services: {a: {image: x, volumes: ['other:/d']}, b: {image: x, volumes: ['data:/d']}}",
                "services: {a: {image: x, volumes: ['data:/d']}, b: {image: x, volumes: ['other:/d']}}",
                "Stop the old b",
            ),
            // One only reads what the other writes.
            (
                "services: {a: {image: x}, b: {image: x, volumes: ['data:/d']}}",
                "services: {a: {image: x, volumes: ['data:/d:ro']}, b: {image: x}}",
                "Stop the old b",
            ),
            // A folder inside another one.
            (
                "services: {a: {image: x}, b: {image: x, volumes: ['/srv/media/films/:/d']}}",
                "services: {a: {image: x, volumes: ['/srv/media:/d']}, b: {image: x}}",
                "Stop the old b",
            ),
            // The port moved.
            (
                "services: {a: {image: x}, b: {image: x, ports: ['80:80']}}",
                "services: {a: {image: x, ports: ['80:80']}, b: {image: x}}",
                "Stop the old b",
            ),
            // The volume nobody named, declared by its ID, and the service got another name.
            (
                &format!("services: {{db: {{image: x, volumes: ['{unnamed}:/d']}}}}"),
                &format!("services: {{postgres: {{image: x, volumes: ['{unnamed}:/d']}}}}"),
                "Stop the old db",
            ),
        ];

        for (before, after, stops) in moved {
            let data = format!("{DATA}\n  {unnamed}: {{external: true}}")
                .replace("{data: {}, other: {}}", "\n  data: {}\n  other: {}");
            let titles = never_both(&format!("{before}{data}"), &format!("{after}{data}"));
            let at = |title: &str| {
                titles
                    .iter()
                    .position(|t| t == title)
                    .unwrap_or_else(|| panic!("{title}: {titles:?}"))
            };
            let first = titles.iter().position(|t| t.starts_with("Start ")).unwrap();
            assert!(at(stops) < first, "{titles:?}");
            assert_eq!(titles.iter().filter(|t| *t == stops).count(), 1);
        }
    }

    #[test]
    fn a_folder_beside_another_one_is_not_inside_it() {
        assert!(contains("/srv/media", "/srv/media/films"));
        assert!(contains("/", "/srv"));
        assert!(contains("/srv/./media/", "/srv/media"));
        assert!(!contains("/srv/media", "/srv/media2"));
        assert!(!contains("/srv/media/films", "/srv/media"));
    }

    #[test]
    fn a_reader_beside_a_reader_stays() {
        let of = |tag: u8| format!("services: {{web: {{image: 'x:{tag}', volumes: ['data:/d:ro']}}}}{DATA}");

        assert!(!never_both(&of(1), &of(2)).iter().any(|title| title.starts_with("Stop")));
    }

    const PAIR: &str = "
services:
  db:
    image: postgres:17
    volumes: ['data:/d']
    healthcheck: {test: [CMD, 'true']}
  web:
    image: x
    ports: ['80:80']
    depends_on: {db: {condition: service_healthy}}
volumes: {data: {}}
";

    /// The placement a good deploy of `stack` left on `machine`, and the images it found.
    fn known(stack: &Stack, machine: &Machine) -> (Placement, BTreeMap<String, String>) {
        let placed = stack
            .services
            .iter()
            .map(|service| {
                let placed = Placed {
                    id: machine.get(&stack.container_name(&service.name)).id.clone(),
                    settings: stack.settings_of(&service.name).unwrap(),
                };
                (service.name.clone(), placed)
            })
            .collect();
        let images = stack
            .image_references()
            .into_iter()
            .map(|reference| (reference, "new".to_owned()))
            .collect();

        (placed, images)
    }

    #[test]
    fn what_did_not_change_is_left_alone() {
        let mut machine = Machine::default();
        machine.deploy(&stack(PAIR));
        let (placed, images) = known(&stack(PAIR), &machine);
        let old = machine.all();
        let decide = |stack: &Stack, images: &BTreeMap<String, String>, old: &[Existing]| {
            Rollout::plan(
                stack,
                &Known {
                    old,
                    placed: &placed,
                    images,
                    only: None,
                },
            )
        };

        assert!(decide(&stack(PAIR), &images, &old).is_empty());

        // The web server waits for the database that goes on running...
        let changed = stack(&PAIR.replace("80:80", "81:80"));
        let rollout = decide(&changed, &images, &old);
        assert_eq!(rollout.unchanged, ["db"]);
        assert_eq!(rollout.changes[0].rehearsal, Rehearsal::Wanted);
        let (_, turns) = switch(&mut machine, &changed, &rollout, &old);
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].waits[0].wait.as_ref().unwrap().container, "s-db");
        assert!(rollout.last_waits(&changed).is_empty(), "nothing new has a check");

        // ...unless its image moved on, or it isn't the container that deploy left, or it crashes or
        // is unwell.
        let mut newer = images.clone();
        newer.insert("postgres:17".into(), "newer".into());
        let mut other = old.clone();
        other[0].id = "somebody made it again".into();
        let mut down = old.clone();
        down[0].up = false;
        let mut sick = old.clone();
        sick[0].unhealthy = true;
        for (images, old) in [(&newer, &old), (&images, &other), (&images, &down), (&images, &sick)] {
            let rollout = decide(&stack(PAIR), images, old);
            assert_eq!(rollout.unchanged, ["web"]);
            assert_eq!(rollout.changes[0].service, "db");
        }
    }

    #[test]
    fn a_name_the_hub_gave_since_replaces_nothing() {
        let with = |hosts: &[(&str, &str)]| {
            let mut stack = stack(PAIR);
            stack.extra_hosts = hosts.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())).collect();
            stack
        };
        let mut machine = Machine::default();
        let before = with(&[("a.internal", "10.0.0.1")]);
        machine.deploy(&before);
        let (placed, images) = known(&before, &machine);
        let old = machine.all();
        let decide = |stack: &Stack| {
            let known = Known {
                old: &old,
                placed: &placed,
                images: &images,
                only: None,
            };
            Rollout::plan(stack, &known)
        };

        let rollout = decide(&with(&[("a.internal", "10.0.0.1"), ("b.internal", "10.0.0.1")]));
        assert!(rollout.is_empty(), "{rollout:?}");
        let newer = BTreeSet::from(["b.internal".to_owned()]);
        assert_eq!(rollout.unheard, BTreeMap::from([("web".to_owned(), newer)]));

        let rollout = decide(&with(&[("a.internal", "10.0.0.2")]));
        assert_eq!(rollout.unchanged, ["db"], "it calls nobody by these names");
        assert_eq!(rollout.changes[0].misled_by, BTreeSet::from(["a.internal".to_owned()]));
    }

    #[test]
    fn an_update_changes_what_it_names_and_compares_nothing() {
        let mut machine = Machine::default();
        machine.deploy(&stack(PAIR));
        let old = machine.all();
        let changed = stack(&PAIR.replace("80:80", "81:80"));

        let rollout = Rollout::plan(
            &changed,
            &Known {
                old: &old,
                placed: &Placement::new(),
                images: &BTreeMap::new(),
                only: Some(&BTreeSet::from(["db".to_owned()])),
            },
        );

        assert_eq!(rollout.unchanged, ["web"]);
        assert_eq!(rollout.changes.len(), 1);
    }

    #[test]
    fn a_trial_needs_the_neighbours_it_will_have() {
        let mut machine = Machine::default();
        machine.deploy(&stack(PAIR));
        let old = machine.all();
        let rehearsal = |yaml: &str, service: &str| {
            let rollout = plan(&stack(yaml), &old);
            let change = rollout.changes.into_iter().find(|change| change.service == service);
            change.unwrap().rehearsal
        };

        assert_eq!(rehearsal(PAIR, "db"), Rehearsal::None, "it would write to the data");
        assert_eq!(rehearsal(PAIR, "web"), Rehearsal::Skipped("db changes too".into()));
        let added = PAIR
            .replace("    depends_on: {db: {condition: service_healthy}}\n", "")
            .replace("volumes: {data", "  cache: {image: x}\nvolumes: {data");
        assert_eq!(rehearsal(&added, "web"), Rehearsal::Skipped("cache is new".into()));
        assert_eq!(rehearsal(&added, "cache"), Rehearsal::None);
        assert!(
            plan(&stack(PAIR), &[])
                .changes
                .iter()
                .all(|change| change.rehearsal == Rehearsal::None)
        );
    }

    #[test]
    fn one_that_starts_beside_the_old_one_is_tried_out_when_its_turn_comes() {
        let web = |tag: u8| format!("  web: {{image: 'x:{tag}', depends_on: [db]}}\n");
        let of = |rest: &str| {
            stack(&format!(
                "services:\n  db: {{image: x, volumes: ['data:/d']}}\n{rest}{DATA}"
            ))
        };
        let mut machine = Machine::default();
        machine.deploy(&of(&web(1)));
        let old = machine.all();
        let tried = |after: &Stack| {
            let mut machine = Machine::default();
            let (_, turns) = switch(&mut machine, after, &plan(after, &old), &old);
            let web = turns.into_iter().find(|turn| turn.service == "web").unwrap();
            web.trial.map(|trial| trial.container)
        };

        assert_eq!(tried(&of(&web(2))).as_deref(), Some("try.s-web"));
        let with_a_port = web(2).replace("depends_on", "ports: ['80:80'], depends_on");
        assert_eq!(tried(&of(&with_a_port)), None, "nobody reaches it beside the old one");
        let before_a_new_one = format!("{}  zoo: {{image: x, depends_on: [web]}}\n", web(2));
        assert_eq!(tried(&of(&before_a_new_one)), None, "a neighbour is yet to come");
    }

    #[test]
    fn a_trial_is_out_of_reach() {
        let mut stack = stack("services: {web: {image: x, ports: ['80:80'], environment: {A: b}}}");
        stack.runtime = Runtime::Docker;
        let trial = Trial::of(&stack, "web").unwrap();
        let args = trial.start.args.join(" ");

        assert_eq!(trial.container, "try.s-web");
        assert!(
            args.starts_with("run --detach --name try.s-web --network name=s,alias=try-web --restart on-failure:5")
        );
        assert!(!args.contains("--publish"));
        assert_eq!(trial.start.env, [("A".to_owned(), "b".to_owned())]);
        assert!(trial.check.is_none());
    }

    #[test]
    fn a_job_runs_again_after_the_old_one() {
        let of = |tag: u8| {
            format!(
                "services: {{seed: {{image: 'x:{tag}', restart: 'no'}}, web: {{image: x, depends_on: {{seed: {{condition: service_completed_successfully}}}}}}}}"
            )
        };
        let mut machine = Machine::default();
        machine.deploy(&stack(&of(1)));
        machine.containers.get_mut("s-seed").unwrap().running = false;
        let old = machine.all();
        let after = stack(&of(2));
        let rollout = plan(&after, &old);

        assert!(rollout.changes[0].exclusive);
        assert_eq!(rollout.changes[0].rehearsal, Rehearsal::None);
        let (_, turns) = switch(&mut machine, &after, &rollout, &old);
        assert!(turns[0].hold.is_empty(), "it has ended");
        assert_eq!(turns[0].aside[0].name, "s-seed");
        assert_eq!(turns[1].waits[0].wait.as_ref().unwrap().container, "next.s-seed");
        assert!(
            return_steps(&old[0], "s", "no", false, false).is_empty(),
            "a finished job isn't run again"
        );
    }

    #[test]
    fn a_check_is_not_waited_for_while_a_neighbour_is_yet_to_come() {
        let yaml = "services: {a: {image: x, healthcheck: {test: [CMD, 'true']}}, b: {image: x}}";
        let waits = |old: &[Existing]| {
            let stack = stack(yaml);
            let mut machine = Machine::default();
            let rollout = plan(&stack, old);
            let (_, turns) = switch(&mut machine, &stack, &rollout, old);
            turns[0].start.iter().filter(|step| step.wait.is_some()).count()
        };
        let mut machine = Machine::default();
        machine.deploy(&stack(yaml));

        assert_eq!(waits(&[]), 0, "nothing answers for b yet");
        assert_eq!(waits(&machine.all()), 1);
        machine.containers.get_mut("s-b").unwrap().running = false;
        assert_eq!(waits(&machine.all()), 0);
    }

    #[test]
    fn an_engine_that_cannot_change_policies_is_not_asked_to() {
        let mut machine = Machine::default();
        machine.deploy(&stack(PAIR));
        let old = machine.all();
        let stack = stack(PAIR);
        let rollout = plan(&stack, &old);
        let create = rollout.create_step(&stack, "db", false).unwrap();
        assert_eq!(argument(&create.args, "--restart"), Some("always"));
        let steps: Vec<Step> = rollout
            .turns(&stack, &old, &[], false)
            .into_iter()
            .flat_map(|turn| [turn.hold, turn.start].concat())
            .collect();

        assert!(steps.iter().any(|step| step.title == "Stop the old db"));
        assert!(
            steps
                .iter()
                .all(|step| step.args.first().is_none_or(|verb| verb != "update"))
        );
    }

    #[test]
    fn a_paused_container_is_woken_before_it_is_stopped() {
        let paused = Existing {
            name: "s-web".into(),
            running: true,
            paused: true,
            restart: "always".into(),
            ..Existing::default()
        };

        let verbs: Vec<String> = hold_steps(&paused, "s", true)
            .into_iter()
            .map(|s| s.args[0].clone())
            .collect();
        assert_eq!(verbs, ["unpause", "stop", "update"]);

        // On the way back it is paused again, and left alone when it was never woken.
        let verbs = |now: &Existing| -> Vec<String> {
            let steps = return_steps(now, "s", "always", true, true);
            steps.into_iter().map(|step| step.args[0].clone()).collect()
        };
        assert!(verbs(&paused).is_empty());
        let held = Existing {
            running: false,
            paused: false,
            restart: "no".into(),
            ..paused
        };
        assert_eq!(verbs(&held), ["update", "start", "pause"]);
    }

    #[test]
    fn one_that_failed_and_is_tried_again_is_stopped() {
        let read = |state: &str, policy: &str, restarts: u32, runtime| {
            let json = format!(
                r#"[{{"Id":"d4","Name":"s-db","RestartCount":{restarts},"State":{state},
                    "HostConfig":{{"RestartPolicy":{policy}}}}}]"#
            );
            Existing::parse(&json, runtime).unwrap().remove(0)
        };
        let verbs = |container: &Existing| -> Vec<String> {
            let steps = hold_steps(container, "s", true);
            steps.into_iter().map(|step| step.args[0].clone()).collect()
        };
        let (failed, fine) = (
            r#"{"Status":"exited","ExitCode":1}"#,
            r#"{"Status":"exited","ExitCode":0}"#,
        );
        let (five, any) = (
            r#"{"Name":"on-failure","MaximumRetryCount":5}"#,
            r#"{"Name":"on-failure"}"#,
        );

        for (state, policy, restarts, runtime, running) in [
            (failed, five, 2, Runtime::Podman, true),
            (failed, any, 9, Runtime::Podman, true),
            (failed, five, 5, Runtime::Podman, false),
            (fine, any, 0, Runtime::Podman, false),
            (failed, five, 2, Runtime::Docker, false),
        ] {
            let db = read(state, policy, restarts, runtime);
            assert_eq!(db.running, running, "{state} {policy} {restarts} {runtime:?}");
            // The look may be from between two tries whatever it says, and the stop does no harm.
            assert_eq!(verbs(&db), ["stop", "update"]);
        }
        let done = read(failed, r#"{"Name":"no"}"#, 0, Runtime::Podman);
        assert!(verbs(&done).is_empty(), "nothing starts it");
        let created = read(r#"{"Status":"created"}"#, any, 0, Runtime::Podman);
        assert_eq!(verbs(&created), ["update"], "it never ran");
    }

    #[test]
    fn a_new_job_is_waited_for_even_if_nothing_new_needs_it() {
        let yaml = "services: {seed: {image: x, restart: 'no', healthcheck: {test: [CMD, 'true']}}, web: {image: x, depends_on: {seed: {condition: service_completed_successfully}}}}";
        let stack = stack(yaml);
        let last = |changes: &[&str]| -> Vec<(String, Until)> {
            let rollout = Rollout::plan(
                &stack,
                &Known {
                    old: &[],
                    placed: &Placement::new(),
                    images: &BTreeMap::new(),
                    only: Some(&changes.iter().map(|name| (*name).to_owned()).collect()),
                },
            );
            let waits = rollout.last_waits(&stack).into_iter().filter_map(|step| step.wait);
            waits.map(|wait| (wait.container, wait.until)).collect()
        };

        assert_eq!(last(&["seed"]), [("next.s-seed".to_owned(), Until::Finished)]);
        assert!(last(&["seed", "web"]).is_empty(), "web's turn waited for it");
        assert!(last(&["web"]).is_empty());
    }

    #[test]
    fn one_that_never_stopped_is_stopped_before_it_starts_again() {
        let stopping = Existing {
            name: "s-web".into(),
            running: true,
            stopping: true,
            restart: "always".into(),
            ..Existing::default()
        };

        let verbs = |steps: Vec<Step>| -> Vec<String> { steps.into_iter().map(|s| s.args[0].clone()).collect() };
        assert_eq!(
            verbs(return_steps(&stopping, "s", "always", true, false)),
            ["stop", "start"]
        );
        assert_eq!(verbs(hold_steps(&stopping, "s", true)), ["stop", "update"]);
    }

    #[test]
    fn both_engines_tell_what_a_container_holds() {
        let podman = r#"[{"Id":"a1","Name":"s-web","Image":"8464","State":{"Status":"exited","Running":false},
          "HostConfig":{"RestartPolicy":{"Name":"always","MaximumRetryCount":0},
            "PortBindings":{"80/tcp":[{"HostIp":"127.0.0.1","HostPort":"8080"}],"53/udp":[{"HostIp":"","HostPort":"53"}]}},
          "Mounts":[{"Type":"volume","Name":"6b91937d7359808594a6a940bf8a1fd18091b65f00c640dc6bc3ca960a18455f","Source":"/v/_data","Destination":"/anon","RW":true},
            {"Type":"volume","Name":"s_data","Source":"/w/_data","Destination":"/data","RW":true},
            {"Type":"bind","Source":"/srv","Destination":"/srv","RW":false},{"Type":"tmpfs","Destination":"/tmp"}]}]"#;
        let web = Existing::parse(podman, Runtime::Podman).unwrap().remove(0);
        assert!(web.running && !web.up, "between two starts of a crash loop");
        assert_eq!(
            web.unnamed_volumes()
                .map(|volume| volume.target.as_str())
                .collect::<Vec<_>>(),
            ["/anon"]
        );
        let mounts: Vec<_> = web
            .mounts
            .iter()
            .map(|m| (m.kind, m.source.as_str(), m.writable))
            .collect();
        assert_eq!(
            mounts[1..],
            [(MountKind::Volume, "s_data", true), (MountKind::Path, "/srv", false)]
        );
        assert_eq!(web.ports.len(), 2);

        let docker = r#"[{"Id":"b2","Name":"/s-web","Image":"sha256:dead","State":{"Status":"exited","Running":false},
          "HostConfig":{"RestartPolicy":{"Name":"on-failure","MaximumRetryCount":5},
            "PortBindings":{"81/tcp":[{"HostIp":"127.0.0.1","HostPort":""}]}},"Mounts":null}]"#;
        let web = Existing::parse(docker, Runtime::Docker).unwrap().remove(0);
        assert_eq!((web.name.as_str(), web.image_id.as_str()), ("s-web", "dead"));
        assert_eq!(web.restart, "on-failure:5");
        assert!(!web.running && web.ports.is_empty() && web.mounts.is_empty());

        for (state, up, unhealthy) in [
            (
                r#"{"Status":"running","Running":true,"Health":{"Status":"unhealthy"}}"#,
                true,
                true,
            ),
            (
                r#"{"Status":"running","Running":true,"Healthcheck":{"Status":"unhealthy"}}"#,
                true,
                true,
            ),
            (
                r#"{"Status":"running","Running":true,"Health":{"Status":"starting"}}"#,
                true,
                false,
            ),
            (r#"{"Status":"restarting","Running":true}"#, false, false),
            (r#"{"Status":"paused","Running":true,"Paused":true}"#, false, false),
            // Podman's, of one whose `stop` never came back.
            (
                r#"{"Status":"stopping","Running":false,"StoppedByUser":true}"#,
                false,
                false,
            ),
        ] {
            let web = Existing::parse(&format!(r#"[{{"Id":"c3","State":{state}}}]"#), Runtime::Docker)
                .unwrap()
                .remove(0);
            assert_eq!((web.running, web.up, web.unhealthy), (true, up, unhealthy), "{state}");
        }
    }

    #[test]
    fn what_somebody_stopped_does_not_count_as_running() {
        let is_running = |state: &str, runtime| {
            let json = format!(
                r#"[{{"Id":"d4","State":{state},"HostConfig":{{"RestartPolicy":{{"Name":"unless-stopped"}}}}}}]"#
            );
            Existing::parse(&json, runtime).unwrap().remove(0).running
        };

        assert!(!is_running(r#"{"Status":"exited","Running":false}"#, Runtime::Docker));
        assert!(is_running(r#"{"Status":"restarting","Running":true}"#, Runtime::Docker));
        assert!(!is_running(
            r#"{"Status":"exited","Running":false,"StoppedByUser":true}"#,
            Runtime::Podman
        ));
        assert!(is_running(
            r#"{"Status":"exited","Running":false,"StoppedByUser":false}"#,
            Runtime::Podman
        ));
    }

    #[test]
    fn ports_collide_on_one_address_or_on_all_of_them() {
        let port = |address: &str, port: u16, protocol: &str| HostPort {
            address: address.into(),
            port,
            protocol: protocol.into(),
        };

        assert!(port("10.0.0.1", 80, "tcp").collides_with(&port("0.0.0.0", 80, "tcp")));
        assert!(port("10.0.0.1", 80, "tcp").collides_with(&port("10.0.0.1", 80, "tcp")));
        assert!(!port("10.0.0.1", 80, "tcp").collides_with(&port("127.0.0.1", 80, "tcp")));
        assert!(!port("", 80, "tcp").collides_with(&port("", 80, "udp")));
        assert!(!port("", 80, "tcp").collides_with(&port("", 81, "tcp")));
    }

    #[test]
    fn a_fixed_port_is_one_with_a_host_half() {
        for (port, fixed) in [
            ("80", false),
            ("80/udp", false),
            ("8080:80", true),
            ("10.0.0.1::80", false),
            ("10.0.0.1:8080:80/tcp", true),
            ("8000-8010:8000-8010", true),
            ("[::1]:8080:80", true),
            ("[::1]::80", false),
        ] {
            let mut stack = stack("services: {web: {image: x}}");
            stack.services[0].ports = vec![port.to_owned()];
            assert_eq!(has_fixed_port(&stack.services[0]), fixed, "{port}");
        }
    }
}
