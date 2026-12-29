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
use crate::health::{Check, Down, RawCheck, RestartPolicy, Timing, Until};
use crate::steady::{ALONE, PATIENCE};
use crate::{Container, Containers, Health, OpsError, Result, Runtime, Stack, StackService};

/// In front of a container's name while it waits for its deploy to succeed.
pub const NEXT: &str = "next.";
/// Older hubs tried new versions out under this name.
const TRIAL: &str = "try.";

/// After how many starts a container that keeps crashing can be given up.
pub(crate) const GIVEN_UP_AFTER: i64 = 5;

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
    /// It is down, and its last run ended with code 0.
    pub ended_well: bool,
    /// How often its engine started it again.
    pub restarts: i64,
    /// Its own check says so.
    pub unhealthy: bool,
    /// Its engine checks its health, with these numbers.
    pub check: Option<Timing>,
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
    /// It publishes a port, also one that its engine picks, which holds none of `ports`.
    pub publishes: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mounted {
    pub kind: MountKind,
    /// The volume's name, or the path on the machine.
    pub source: String,
    /// The folder on the machine. Empty where the engine doesn't tell.
    pub folder: String,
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
            // Somebody may have mounted the very folder of a volume.
            (MountKind::Path, _) | (_, MountKind::Path) => {
                let are_known = !self.folder.is_empty() && !other.folder.is_empty();
                are_known && (contains(&self.folder, &other.folder) || contains(&other.folder, &self.folder))
            }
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
        starts_again_after_any_end(&self.restart) || self.publishes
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
    #[serde(default)]
    config: RawConfig,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct RawConfig {
    /// Also of a container whose check is its image's.
    healthcheck: Option<RawCheck>,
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
    restart_policy: RestartPolicy,
    port_bindings: Option<BTreeMap<String, Option<Vec<RawBinding>>>>,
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
        let down = Down {
            status: &raw.state.status,
            exit_code: raw.state.exit_code,
            restarts: raw.restart_count.into(),
            stopped_by_user: raw.state.stopped_by_user,
        };
        let comes_back = policy.brings_back(&down, runtime);
        let paused = raw.state.status == "paused";
        let stopping = raw.state.status == "stopping";
        let health = raw.state.health.or(raw.state.healthcheck).unwrap_or_default();
        let bindings = raw.host_config.port_bindings.unwrap_or_default();

        Self {
            id: raw.id,
            name: raw.name.trim_start_matches('/').to_owned(),
            image_id: bare_id(&raw.image),
            running: raw.state.running || paused || stopping || raw.state.status == "restarting" || comes_back,
            up: raw.state.running && !paused && !stopping && raw.state.status != "restarting",
            ended_well: matches!(raw.state.status.as_str(), "exited" | "stopped") && raw.state.exit_code == 0,
            restarts: raw.restart_count.into(),
            unhealthy: health.status == "unhealthy",
            check: raw.config.healthcheck.and_then(RawCheck::timing),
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
            publishes: bindings.values().flatten().any(|bindings| !bindings.is_empty()),
            ports: bindings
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
    /// One of `StackService.mounts`. `None` for a volume without a name.
    fn of_file(mount: &str) -> Option<Self> {
        let mut parts = mount.splitn(3, ':');
        let (source, target, options) = (parts.next()?, parts.next()?, parts.next());
        let is_path = source.starts_with('/');

        Some(Self {
            kind: if is_path { MountKind::Path } else { MountKind::Volume },
            source: source.to_owned(),
            folder: if is_path { source.to_owned() } else { String::new() },
            target: target.to_owned(),
            writable: !options.is_some_and(|options| options.split(',').any(|option| option == "ro")),
        })
    }

    fn read(raw: RawMount) -> Option<Self> {
        let unnamed = raw.name.len() == 64 && raw.name.bytes().all(|byte| byte.is_ascii_hexdigit());
        let (kind, source) = match raw.kind.as_str() {
            "volume" if unnamed => (MountKind::Unnamed, raw.name),
            "volume" => (MountKind::Volume, raw.name),
            "bind" => (MountKind::Path, raw.source.clone()),
            _ => return None,
        };

        Some(Self {
            kind,
            source,
            folder: raw.source,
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
    /// The hub's names that lead elsewhere since the old container was made, when nothing but them
    /// asks for a new one.
    pub misled_by: BTreeSet<String>,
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
    /// Stops what is in the way and keeps it stopped through a reboot.
    pub hold: Vec<Step>,
    /// Starts the new one and waits for its check.
    pub start: Vec<Step>,
    /// Every changed service whose turn comes later still answers from its old container.
    pub settled: bool,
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

        let changes = changed
            .iter()
            .map(|service| Change {
                service: service.name.clone(),
                exclusive: is_one_shot(stack, service) || writes(service) || has_fixed_port(service),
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

    /// The changed services whose new container can't run beside an old one that this deploy replaces
    /// because of what they keep: one of the two writes it. By the file, so also before anything is made.
    pub fn sharing_data(&self, stack: &Stack, old: &[Existing]) -> BTreeSet<String> {
        let kept: BTreeSet<String> = self.unchanged.iter().map(|name| stack.container_name(name)).collect();
        let shares = |service: &StackService| {
            let mounts: Vec<Mounted> = service
                .mounts
                .iter()
                .filter_map(|mount| Mounted::of_file(mount))
                .collect();
            old.iter()
                .filter(|old| !kept.contains(&old.name))
                .flat_map(|old| &old.mounts)
                .any(|theirs| mounts.iter().any(|ours| ours.is_shared_with(theirs)))
        };

        stack
            .services
            .iter()
            .filter(|service| self.changes(&service.name) && (writes(service) || shares(service)))
            .map(|service| service.name.clone())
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
        let mut finished: BTreeSet<&str> = BTreeSet::new();
        // New containers that already run and that another one may be waiting for: those whose check
        // isn't answered yet, and those without one.
        let mut unproven: BTreeSet<&str> = BTreeSet::new();
        let mut unchecked: BTreeSet<&str> = BTreeSet::new();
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
                    let of = dependency.service.as_str();
                    match dependency.condition {
                        Condition::ServiceStarted => None,
                        // Asked again for every dependent: minutes can lie between two of them.
                        Condition::ServiceHealthy => {
                            unproven.remove(of);
                            let patience = unproven.is_empty().then_some(PATIENCE);
                            Some(self.wait_until_healthy(stack, of, old, new, patience))
                        }
                        Condition::ServiceCompletedSuccessfully => {
                            unchecked.remove(of);
                            finished.insert(of).then(|| self.wait_until_finished(stack, of))
                        }
                    }
                })
                .collect();

            let mut start = Vec::new();
            if can_change_restart {
                let policy = stack.runtime.restart_policy(&service.restart);
                start.extend((policy != "no").then(|| restart_step(&service.name, &container, policy)));
            }
            start.push(start_step(&format!("Start {}", service.name), &container));
            // One that asks a service whose turn is yet to come would wait in vain for a neighbour
            // that isn't there. The last waits see to it then. One that is paused, crashes or is unwell
            // answers nobody.
            let later_ones_answer = self.changes[place + 1..].iter().all(|later| {
                let name = stack.container_name(&later.service);
                !held.contains(name.as_str()) && old.iter().any(|old| old.name == name && old.up && !old.unhealthy)
            });
            // The end of a job somebody waits for is its proof.
            let is_checked = !is_waited_for(stack, &service.name) && check_of(stack, service, made).is_some();
            if later_ones_answer && is_checked {
                let patience = match unchecked.is_empty() {
                    true => ALONE,
                    false => PATIENCE,
                };
                let patience = unproven.is_empty().then_some(patience);
                start.push(self.own_wait(stack, service, new, patience));
            } else if is_checked {
                unproven.insert(&service.name);
            } else {
                unchecked.insert(&service.name);
            }
            turns.push(Turn {
                service: service.name.clone(),
                hold: aside
                    .iter()
                    .flat_map(|old| hold_steps(old, &stack.name, can_change_restart))
                    .collect(),
                aside: aside.into_iter().cloned().collect(),
                container,
                waits,
                start,
                settled: later_ones_answer,
            });
        }

        turns
    }

    /// A deploy has succeeded only once every new service with a check of its own is healthy,
    /// including one already waited for: it may have turned unhealthy since. And once every new job
    /// is through that only services which stay as they are would wait for.
    ///
    /// `unproven` are the services with a check that was not waited for when their turn came.
    pub fn last_waits(&self, stack: &Stack, new: &[Existing], unproven: &BTreeSet<String>) -> Vec<Step> {
        let mut unproven = unproven.clone();

        stack
            .services
            .iter()
            .filter(|service| self.changes(&service.name))
            .filter_map(|service| {
                let mut dependents = finish_dependents(stack, &service.name).peekable();
                if dependents.peek().is_none() {
                    let is_checked = check_of(stack, service, self.made(stack, &service.name, new)).is_some();
                    return is_checked.then(|| {
                        unproven.remove(&service.name);
                        let patience = unproven.is_empty().then_some(PATIENCE);
                        self.own_wait(stack, service, new, patience)
                    });
                }
                let was_waited_for = dependents.any(|dependent| self.changes(&dependent.name));

                (!was_waited_for).then(|| self.wait_until_finished(stack, &service.name))
            })
            .collect()
    }

    /// The changed services that a health check proves. Whatever is neither among them nor waited for
    /// until it ends has to be watched.
    pub fn checked(&self, stack: &Stack, new: &[Existing]) -> BTreeSet<String> {
        stack
            .services
            .iter()
            .filter(|service| self.changes(&service.name) && !is_waited_for(stack, &service.name))
            .filter(|service| check_of(stack, service, self.made(stack, &service.name, new)).is_some())
            .map(|service| service.name.clone())
            .collect()
    }

    /// The new container of a service, among those the deploy made.
    fn made<'a>(&self, stack: &Stack, service: &str, new: &'a [Existing]) -> Option<&'a Existing> {
        let name = self.container_of(stack, service);
        new.iter().find(|container| container.name == name)
    }

    fn wait_until_finished(&self, stack: &Stack, service: &str) -> Step {
        Step::wait(stack.wait_for(service, self.container_of(stack, service), Until::Finished, None))
    }

    /// The wait of a dependent for this service, whose container may be a new or an old one.
    fn wait_until_healthy(
        &self,
        stack: &Stack,
        service: &str,
        old: &[Existing],
        new: &[Existing],
        patience: Option<u32>,
    ) -> Step {
        let container = self.container_of(stack, service);
        let stands = new.iter().chain(old).find(|standing| standing.name == container);
        let check = stack
            .services
            .iter()
            .find(|other| other.name == service)
            .and_then(|service| match check_of(stack, service, stands) {
                // It may be a job, whose image's check says nothing of it. Whoever waits decides.
                None => stands?.check.map(|timing| Check {
                    timing,
                    from_image: true,
                }),
                check => check,
            });

        let mut wait = stack.wait_for(service, container, Until::Healthy, check);
        wait.patience = patience;

        Step::wait(wait)
    }

    /// The wait of the deploy itself for the new container of a service that has a check.
    fn own_wait(&self, stack: &Stack, service: &StackService, new: &[Existing], patience: Option<u32>) -> Step {
        let container = self.container_of(stack, &service.name);
        let check = check_of(stack, service, self.made(stack, &service.name, new));
        let mut wait = stack.wait_for(&service.name, container, Until::Healthy, check);
        wait.may_end = !is_to_stay(stack, service);
        wait.patience = patience;

        Step::wait(wait)
    }
}

/// The check that proves a service's container, if any. The file decides whether there is one, and the
/// container knows the numbers its engine uses: Docker takes those the file leaves out from the image.
pub(crate) fn check_of(stack: &Stack, service: &StackService, container: Option<&Existing>) -> Option<Check> {
    let engines = container.and_then(|container| container.check);
    match &service.health {
        Some(Health::Check(check)) => Some(Check {
            timing: engines.unwrap_or_else(|| check.timing()),
            from_image: false,
        }),
        Some(Health::Disabled) => None,
        // A migration often runs the app's image, whose check asks a server the job never starts.
        None if is_job(stack, service) => None,
        None => engines.map(|timing| Check {
            timing,
            from_image: true,
        }),
    }
}

/// Whether a service does its work once and ends.
fn is_one_shot(stack: &Stack, service: &StackService) -> bool {
    service.restart == "no" || is_waited_for(stack, &service.name)
}

/// Whether a service is one that is through once it has ended. A server that nothing starts again
/// is not: when it ends it is down.
pub fn is_job(stack: &Stack, service: &StackService) -> bool {
    is_one_shot(stack, service) && !is_to_stay(stack, service)
}

/// Whether others start only once this service has finished.
pub(crate) fn is_waited_for(stack: &Stack, service: &str) -> bool {
    finish_dependents(stack, service).next().is_some()
}

/// Whether a restart policy starts a container again however it ended.
pub(crate) fn starts_again_after_any_end(policy: &str) -> bool {
    policy != "no" && !policy.starts_with("on-failure")
}

/// The services that start only once this one has finished.
fn finish_dependents<'a>(stack: &'a Stack, service: &'a str) -> impl Iterator<Item = &'a StackService> {
    stack.services.iter().filter(move |other| {
        other.depends_on.iter().any(|dependency| {
            dependency.service == service && dependency.condition == Condition::ServiceCompletedSuccessfully
        })
    })
}

/// Whether a service that ends with code 0 is down, and not done. One that nothing starts again after
/// that may be a job, unless it publishes a port.
pub fn is_to_stay(stack: &Stack, service: &StackService) -> bool {
    !is_waited_for(stack, &service.name) && (starts_again_after_any_end(&service.restart) || !service.ports.is_empty())
}

/// Whether a service can write to data that outlives its container.
pub fn writes(service: &StackService) -> bool {
    service
        .mounts
        .iter()
        .filter_map(|mount| Mounted::of_file(mount))
        .any(|mount| mount.writable)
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
    use std::time::Duration;

    use super::*;
    use crate::health::WAIT_CAP;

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
            folder: match kind {
                MountKind::Path => source.clone(),
                _ => String::new(),
            },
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
                        publishes: arguments(&step.args, "--publish").next().is_some(),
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
        steps.extend(rollout.last_waits(stack, &[], &BTreeSet::new()));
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
    fn a_volume_is_the_folder_it_lies_in() {
        let with = |mount: &str| {
            let json = format!(r#"[{{"Id":"a1","State":{{"Status":"running"}},"Mounts":[{mount}]}}]"#);
            Existing::parse(&json, Runtime::Podman).unwrap().remove(0)
        };
        let volume = |writable: bool| {
            with(&format!(
                r#"{{"Type":"volume","Name":"s_data","Source":"/w/s_data/_data","Destination":"/d","RW":{writable}}}"#
            ))
        };
        let bind = |source: &str, writable: bool| {
            with(&format!(
                r#"{{"Type":"bind","Source":"{source}","Destination":"/d","RW":{writable}}}"#
            ))
        };

        for (source, shared) in [
            ("/w/s_data/_data", true),
            ("/w", true),
            ("/w/s_data/_data/base", true),
            ("/w/s_other/_data", false),
        ] {
            for (ours, theirs) in [(true, true), (true, false), (false, true), (false, false)] {
                let (volume, bind) = (volume(ours), bind(source, theirs));
                let expected = shared && (ours || theirs);
                assert_eq!(volume.is_in_the_way_of(&bind), expected, "{source} {ours} {theirs}");
                assert_eq!(bind.is_in_the_way_of(&volume), expected, "{source} {ours} {theirs}");
            }
        }
        // An engine that doesn't say where it lies leaves the names.
        let nowhere = with(r#"{"Type":"volume","Name":"s_data","Destination":"/d","RW":true}"#);
        assert!(!nowhere.is_in_the_way_of(&bind("/srv", true)));
        assert!(nowhere.is_in_the_way_of(&volume(true)));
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
        let (_, turns) = switch(&mut machine, &changed, &rollout, &old);
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].waits[0].wait.as_ref().unwrap().container, "s-db");
        assert!(
            rollout.last_waits(&changed, &[], &BTreeSet::new()).is_empty(),
            "nothing new has a check"
        );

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
        machine.containers.get_mut("s-b").unwrap().up = false;
        assert_eq!(waits(&machine.all()), 0);
    }

    #[test]
    fn one_that_crashes_gets_time_for_what_it_may_be_waiting_for() {
        let checked = "healthcheck: {test: x}";
        // Whether each turn is settled, and the patience of the wait it ends with.
        let turns = |yaml: &str, old: &[Existing]| -> Vec<(bool, Option<Option<u32>>)> {
            let stack = stack(yaml);
            let mut machine = Machine::default();
            let (_, turns) = switch(&mut machine, &stack, &plan(&stack, old), old);
            let own = |turn: &Turn| turn.start.last().unwrap().wait.as_ref().map(|wait| wait.patience);
            turns.iter().map(|turn| (turn.settled, own(turn))).collect()
        };

        let alone = format!("services: {{a: {{image: x, {checked}}}}}");
        assert_eq!(turns(&alone, &[]), [(true, Some(Some(ALONE)))]);
        let plain = format!("services: {{a: {{image: x}}, b: {{image: x, {checked}}}}}");
        assert_eq!(turns(&plain, &[]), [(false, None), (true, Some(Some(PATIENCE)))]);
        let both = format!("services: {{a: {{image: x, {checked}}}, b: {{image: x, {checked}}}}}");
        assert_eq!(turns(&both, &[]), [(false, None), (true, Some(None))]);

        // The first may be crashing only because the second doesn't answer.
        type State = fn(&mut Existing);
        let states: [State; 3] = [
            |old| (old.up, old.paused) = (false, true),
            |old| old.up = false,
            |old| old.unhealthy = true,
        ];
        for is_down in states {
            let mut machine = Machine::default();
            machine.deploy(&stack(&both));
            let neighbour = machine.containers.get_mut("s-b").unwrap();
            is_down(neighbour);
            assert!(neighbour.running);
            assert!(!turns(&both, &machine.all())[0].0);
        }
        let mut machine = Machine::default();
        machine.deploy(&stack(&both));
        assert_eq!(
            turns(&both, &machine.all()),
            [(true, Some(Some(ALONE))), (true, Some(Some(ALONE)))],
            "the first is healthy by then"
        );

        // At the end the one that was left out is asked first or last.
        let (stack, mut machine) = (stack(&both), Machine::default());
        let rollout = plan(&stack, &[]);
        switch(&mut machine, &stack, &rollout, &[]);
        let last = |unproven: &str| -> Vec<Option<u32>> {
            let unproven = BTreeSet::from([unproven.to_owned()]);
            let waits = rollout.last_waits(&stack, &machine.all(), &unproven).into_iter();
            waits.map(|step| step.wait.unwrap().patience).collect()
        };
        assert_eq!(last("a"), [Some(PATIENCE), Some(PATIENCE)]);
        assert_eq!(last("b"), [None, Some(PATIENCE)]);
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
            let waits = rollout
                .last_waits(&stack, &[], &BTreeSet::new())
                .into_iter()
                .filter_map(|step| step.wait);
            waits.map(|wait| (wait.container, wait.until)).collect()
        };

        assert_eq!(last(&["seed"]), [("next.s-seed".to_owned(), Until::Finished)]);
        assert!(last(&["seed", "web"]).is_empty(), "web's turn waited for it");
        assert!(last(&["web"]).is_empty());
    }

    /// Containers as both engines print them right after their `create`.
    #[test]
    fn an_images_check_is_read_from_the_container() {
        let check = |check: &str| {
            let json = format!(r#"[{{"Id":"a1","State":{{"Status":"created"}},"Config":{{{check}}}}}]"#);
            Existing::parse(&json, Runtime::Docker).unwrap().remove(0).check
        };
        let seconds = |seconds: u64| Some(Duration::from_secs(seconds));

        // Podman fills in every number, Docker leaves out what nobody set.
        assert_eq!(
            check(
                r#""Healthcheck":{"Test":["CMD-SHELL","true"],"Interval":7000000000,"Timeout":30000000000,"Retries":3}"#
            ),
            Some(Timing {
                start_period: None,
                interval: seconds(7),
                timeout: seconds(30),
                retries: Some(3),
                start_interval: None,
            })
        );
        let docker = check(r#""Healthcheck":{"Test":["CMD","ak"],"Interval":0,"StartPeriod":120000000000}"#).unwrap();
        assert_eq!((docker.start_period, docker.retries), (seconds(120), None));
        assert_eq!(
            docker.limit(),
            Duration::from_secs(120 + 4 * 60 + 30),
            "zero is not set"
        );
        // Docker before 29 makes the first check after a start interval, however short the start period is.
        let late = r#""Healthcheck":{"Test":["CMD","x"],"Interval":1000000000,"Timeout":1000000000,"Retries":1,"StartPeriod":10000000000,"StartInterval":120000000000}"#;
        assert_eq!(check(late).unwrap().limit(), Duration::from_secs(120 + 4 + 30));
        for none in [
            r#""Healthcheck":{"Test":["NONE"]}"#,
            r#""Healthcheck":{"Test":[]}"#,
            r#""Healthcheck":{}"#,
            r#""Healthcheck":null"#,
            "",
        ] {
            assert_eq!(check(none), None, "{none}");
        }
    }

    #[test]
    fn the_file_goes_before_the_image() {
        let ours = Timing {
            interval: Some(Duration::from_secs(300)),
            ..Timing::default()
        };
        let container = Existing {
            check: Some(ours),
            ..Existing::default()
        };
        let of_file = "healthcheck: {test: x, interval: 5s}";
        // What the container has, and whether that counts and is the image's.
        for (settings, expected) in [
            (of_file, Some(false)),
            ("healthcheck: {disable: true}", None),
            ("restart: always", Some(true)),
            ("restart: 'no'", None),
            ("restart: 'no', ports: ['80:80']", Some(true)),
            ("restart: on-failure", Some(true)),
            ("restart: on-failure, ports: ['80:80']", Some(true)),
        ] {
            let stack = stack(&format!("services: {{web: {{image: x, {settings}}}}}"));
            let check = check_of(&stack, &stack.services[0], Some(&container));
            assert_eq!(check.map(|check| check.from_image), expected, "{settings}");
            assert!(
                check.is_none_or(|check| check.timing == ours),
                "the engine's numbers: {settings}"
            );
        }
        let job = stack(
            "services: {web: {image: x}, app: {image: x, depends_on: {web: {condition: service_completed_successfully}}}}",
        );
        let web = job.services.iter().find(|service| service.name == "web").unwrap();
        assert_eq!(
            check_of(&job, web, Some(&container)),
            None,
            "somebody waits for its end"
        );

        let stack = stack(&format!("services: {{web: {{image: x, {of_file}}}}}"));
        let web = &stack.services[0];
        let check = check_of(&stack, web, Some(&Existing::default())).unwrap();
        assert_eq!(check.timing.interval, Some(Duration::from_secs(5)), "all there is");
    }

    #[test]
    fn an_images_own_check_brings_its_own_numbers() {
        let stack =
            stack("services: {db: {image: x}, web: {image: x, depends_on: {db: {condition: service_healthy}}}}");
        let mut machine = Machine::default();
        let rollout = plan(&stack, &[]);
        switch(&mut machine, &stack, &rollout, &[]);
        let limits = |new: &[Existing]| -> Vec<(bool, Duration)> {
            let turns = rollout.turns(&stack, &[], new, true);
            let last = rollout.last_waits(&stack, new, &BTreeSet::new());
            let steps = turns
                .iter()
                .flat_map(|turn| turn.waits.iter().chain(&turn.start))
                .chain(&last);
            steps
                .filter_map(|step| step.wait.as_ref())
                .map(|wait| (wait.check.is_some_and(|check| check.from_image), wait.limit))
                .collect()
        };

        let mut new = machine.all();
        assert_eq!(
            limits(&new),
            [(false, WAIT_CAP)],
            "without a check the first look fails it"
        );
        let db = new
            .iter_mut()
            .find(|container| container.name.ends_with("-db"))
            .unwrap();
        db.check = Some(Timing {
            interval: Some(Duration::from_secs(300)),
            ..Timing::default()
        });
        let limit = Duration::from_secs(600);
        assert_eq!(
            limits(&new),
            [(true, limit), (true, limit)],
            "its dependent's, and the last one"
        );
        new.retain(|container| !container.name.ends_with("-db"));
        // An unchanged one is asked with the numbers of the container that runs.
        let only = Rollout {
            unchanged: vec!["db".into()],
            changes: rollout
                .changes
                .iter()
                .filter(|change| change.service == "web")
                .cloned()
                .collect(),
            ..rollout.clone()
        };
        let old = [Existing {
            name: "s-db".into(),
            check: Some(Timing {
                interval: Some(Duration::from_secs(1)),
                timeout: Some(Duration::from_secs(1)),
                ..Timing::default()
            }),
            ..Existing::default()
        }];
        let waits = only.turns(&stack, &old, &new, true).remove(0).waits;
        assert_eq!(waits[0].wait.as_ref().unwrap().limit, Duration::from_secs(4 * 2 + 30));
    }

    #[test]
    fn a_server_that_nothing_starts_again_has_to_stay() {
        for (settings, stays, job) in [
            ("restart: 'no'", false, true),
            ("restart: 'no', ports: ['80:80']", true, false),
            ("restart: on-failure", false, false),
            ("restart: 'on-failure:3', ports: ['80:80']", true, false),
            ("restart: always", true, false),
        ] {
            let stack = stack(&format!("services: {{web: {{image: x, {settings}}}}}"));
            let web = &stack.services[0];
            assert_eq!(is_to_stay(&stack, web), stays, "{settings}");
            assert_eq!(is_job(&stack, web), job, "{settings}");
            let mut machine = Machine::default();
            machine.deploy(&stack);
            assert_eq!(machine.get("s-web").has_to_stay(), stays, "{settings}");
        }
    }

    #[test]
    fn a_job_somebody_waits_for_is_never_asked_for_its_health() {
        let stack = stack(
            "services: {migrate: {image: x, restart: 'no', healthcheck: {test: x}}, web: {image: x, depends_on: {migrate: {condition: service_completed_successfully}}}}",
        );
        let mut machine = Machine::default();
        machine.deploy(&stack);
        let old = machine.all();
        let rollout = plan(&stack, &old);
        let (_, turns) = switch(&mut machine, &stack, &rollout, &old);

        assert!(turns[0].settled && turns[0].service == "migrate");
        assert!(turns[0].start.iter().all(|step| step.wait.is_none()));
        assert_eq!(turns[1].waits[0].wait.as_ref().unwrap().until, Until::Finished);
        assert!(rollout.checked(&stack, &machine.all()).is_empty());
        let alone = Rollout {
            changes: vec![rollout.changes[0].clone()],
            ..rollout
        };
        let last = alone.last_waits(&stack, &machine.all(), &BTreeSet::new());
        assert_eq!(last[0].wait.as_ref().unwrap().until, Until::Finished);
    }

    #[test]
    fn every_new_container_is_waited_for_or_watched() {
        let stack = stack(
            "services:
  checked: {image: x, healthcheck: {test: x}}
  image: {image: x}
  plain: {image: x}
  off: {image: x, healthcheck: {disable: true}}
  seed: {image: x, restart: 'no'}
  worker: {image: x, restart: on-failure}
  migrate: {image: x, restart: 'no', healthcheck: {test: x}}
  web: {image: x, depends_on: {migrate: {condition: service_completed_successfully}}}",
        );
        let mut machine = Machine::default();
        let rollout = plan(&stack, &[]);
        let (_, turns) = switch(&mut machine, &stack, &rollout, &[]);
        let mut new = machine.all();
        for container in &mut new {
            let has_one = ["image", "seed"].iter().any(|name| container.name.ends_with(name));
            container.check = has_one.then(Timing::default);
        }

        let checked = rollout.checked(&stack, &new);
        assert_eq!(checked, ["checked", "image"].map(str::to_owned).into());
        let healthy: BTreeSet<String> = rollout
            .last_waits(&stack, &new, &BTreeSet::new())
            .into_iter()
            .filter_map(|step| step.wait)
            .map(|wait| wait.service)
            .collect();
        assert_eq!(healthy, checked, "each of them is asked at the end");
        let started = crate::steady::Started {
            containers: rollout.new_containers(&stack),
            checked: checked.clone(),
            ..Default::default()
        };
        let mut covered = crate::steady::tests::names(&stack, &started);
        assert_eq!(covered, ["off", "plain", "seed", "web", "worker"]);
        covered.extend(checked);
        let ends = |steps: &[Step]| -> Vec<String> {
            let waits = steps.iter().filter_map(|step| step.wait.as_ref());
            waits
                .filter(|wait| wait.until == Until::Finished)
                .map(|wait| wait.service.clone())
                .collect()
        };
        let web = turns.iter().find(|turn| turn.service == "web").unwrap();
        assert_eq!(ends(&web.waits), ["migrate"], "the one who needs it waits");
        covered.extend(turns.iter().flat_map(|turn| ends(&turn.waits)));
        covered.extend(ends(&rollout.last_waits(&stack, &new, &BTreeSet::new())));
        covered.sort();
        let mut all: Vec<String> = stack.services.iter().map(|service| service.name.clone()).collect();
        all.sort();
        assert_eq!(covered, all);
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
        assert!(web.has_to_stay(), "it publishes a port that Docker picks");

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
