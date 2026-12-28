//! What stands between a page about a volume and the helper container that opens it: whether the
//! hub is at work on the volume, whether something runs on it, and whether the helper's image is
//! on its machine yet.

use std::collections::{BTreeMap, HashMap};
use std::pin::pin;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use hub_ops::compose::STACK_LABEL;
use hub_ops::database::DATABASE_LABEL;
use hub_ops::labels::HELPER_LABEL;
use hub_ops::{ContainerDetails, Engine, FileError, OpsError, inventory};
use laravel::task;
use tokio::sync::{mpsc, oneshot};

use crate::config::hub::Hub;
use crate::models::{Database, Deployment, Service};
use crate::support::displays::Displays;
use crate::support::machines::{self, Busy, Machine};

/// How often an open terminal or an upload looks whether the hub needs the volume.
const LOOK: Duration = Duration::from_secs(2);

/// How long the answer to what the hub is doing right now may take.
const ASK: Duration = Duration::from_secs(5);

pub const HUBS_OWN: &str = "Rizzy Hub keeps its data in this volume, so it can't be opened here.";

pub type Labels = BTreeMap<String, String>;

/// Why a volume can't be opened.
pub enum Closed {
    /// There is none of that name.
    Missing,
    /// It is one of the hub's own.
    HubsOwn,
    /// Its machine gave this answer, or none.
    Unanswered(String),
}

impl Closed {
    /// For a page or a terminal that is open already, where a status code tells nobody anything.
    pub fn words(&self, volume: &str, machine: &Machine) -> String {
        match self {
            Self::Missing => format!("There is no volume {volume} on {}.", machine.name),
            Self::HubsOwn => HUBS_OWN.into(),
            Self::Unanswered(error) => error.clone(),
        }
    }
}

/// The volume, unless it is not to be opened. Asked before every helper: the engine would make a
/// volume that isn't there, and the labels tell whose it is.
pub async fn find(machine: &Machine, name: &str) -> Result<inventory::Volume, Closed> {
    if !hub_ops::is_valid_name(name) {
        return Err(Closed::Missing);
    }
    let volume = machines::answer(machine.engine.volume(name))
        .await
        .map_err(Closed::Unanswered)?
        .ok_or(Closed::Missing)?;

    match inventory::hubs_part(&volume.name, &volume.labels) {
        Some(_) => Err(Closed::HubsOwn),
        None => Ok(volume),
    }
}

/// The machine and the volume of a request, or why the machine didn't say. Without such a volume,
/// or for one of the hub's own, there is no answer at all.
pub async fn open(
    hub: &Hub,
    server: &str,
    name: &str,
) -> laravel::Result<Result<(Machine, inventory::Volume), String>> {
    let machine = Machine::find(server, hub).await?;

    match find(&machine, name).await {
        Ok(volume) => Ok(Ok((machine, volume))),
        Err(Closed::Missing) => Err(laravel::abort(404)),
        Err(Closed::HubsOwn) => Err(laravel::abort(403)),
        Err(Closed::Unanswered(error)) => Ok(Err(error)),
    }
}

/// `open` for a change, which waits for the hub's own work on the volume.
pub async fn open_to_write(
    hub: &Hub,
    server: &str,
    name: &str,
) -> laravel::Result<Result<(Machine, inventory::Volume), String>> {
    let opened = open(hub, server, name).await?;
    let Ok((machine, volume)) = &opened else {
        return Ok(opened);
    };

    Ok(match work_now(machine, volume).await? {
        Ok(None) => opened,
        Ok(Some(work)) => Err(wait_for(&work)),
        Err(error) => Err(error),
    })
}

/// Whose work a volume has to wait for: the labels of the volume and of every container that has
/// it. An external or unnamed volume doesn't say itself which service it belongs to.
pub fn claims(volume: &inventory::Volume, users: &[&ContainerDetails]) -> Vec<Labels> {
    std::iter::once(&volume.labels)
        .chain(users.iter().map(|container| &container.labels))
        .cloned()
        .collect()
}

/// `claims`, with the containers the machine has now, or why it didn't say.
pub async fn ask_claims(machine: &Machine, volume: &inventory::Volume) -> Result<Vec<Labels>, String> {
    let containers = machines::answer(machine.engine.details()).await?;

    Ok(claims(volume, &users(&volume.name, &containers)))
}

/// `work_on` for a volume whose users nobody asked for yet. The machine is asked only while the
/// hub works on anything at all.
async fn work_now(machine: &Machine, volume: &inventory::Volume) -> laravel::Result<Result<Option<String>, String>> {
    if Busy::load().await?.is_idle() {
        return Ok(Ok(None));
    }

    match ask_claims(machine, volume).await {
        Ok(claims) => work_on(&claims).await.map(Ok),
        Err(error) => Ok(Err(error)),
    }
}

pub fn wait_for(work: &str) -> String {
    format!("The hub is {work}. Try again when it is done.")
}

/// What the hub is doing with a service or database the volume belongs to, by its `claims`, such
/// as "backing up Wiki". Its files may be read meanwhile, not written.
pub async fn work_on(claims: &[Labels]) -> laravel::Result<Option<String>> {
    let busy = Busy::load().await?;
    let Some(labels) = claims.iter().find(|labels| busy.reason(labels).is_some()) else {
        return Ok(None);
    };

    if let Some(stack) = labels.get(STACK_LABEL) {
        let service = Service::query().filter(Service::app_name.eq(stack)).first().await?;
        let Some(service) = service else { return Ok(None) };
        let operation = Deployment::query()
            .filter(Deployment::service_id.eq(service.id))
            .filter(Deployment::status.is_in(["queued", "running", "waiting"]))
            .order_by(Deployment::id)
            .first()
            .await?;
        let doing = match operation {
            None => "backing up",
            Some(operation) => match operation.action.as_str() {
                "stop" => "stopping",
                "remove" => "removing",
                "restore" => "restoring",
                _ => "deploying",
            },
        };
        return Ok(Some(format!("{doing} {}", service.name)));
    }

    let container = labels.get(DATABASE_LABEL).cloned().unwrap_or_default();
    let database = Database::query()
        .filter(Database::container.eq(container))
        .first()
        .await?;

    Ok(database.map(|database| {
        let doing = match database.status.as_str() {
            "removing" => "removing",
            "restoring" => "restoring",
            "deploying" | "updating" => "deploying",
            _ => "backing up",
        };
        format!("{doing} {}", database.name)
    }))
}

/// Waits until the hub starts work on the volume, and says which. An answer that could not be had
/// ends nothing.
pub async fn until_work(claims: &[Labels]) -> String {
    loop {
        if let Ok(Some(work)) = work_on(claims).await {
            return work;
        }
        task::sleep(LOOK).await;
    }
}

/// Looks out for work on a volume on behalf of a socket, which has no way to the database itself.
/// Ends with it.
pub struct Watch {
    work: oneshot::Receiver<String>,
    asks: mpsc::Sender<oneshot::Sender<Option<String>>>,
}

impl Watch {
    pub fn on(claims: Vec<Labels>) -> Self {
        let (said, work) = oneshot::channel();
        let (asks, mut asked) = mpsc::channel::<oneshot::Sender<Option<String>>>(1);
        task::spawn(async move {
            let mut said = Some(said);
            let mut begins = pin!(until_work(&claims));
            loop {
                task::select! {
                    work = &mut begins, if said.is_some() => {
                        let _ = said.take().map(|said| said.send(work));
                    }
                    ask = asked.recv() => match ask {
                        Some(answer) => { let _ = answer.send(work_on(&claims).await.ok().flatten()); }
                        None => return,
                    }
                }
            }
        });

        Self { work, asks }
    }

    /// Waits until the hub starts work on the volume.
    pub async fn begun(&mut self) -> String {
        match (&mut self.work).await {
            Ok(work) => work,
            Err(_) => std::future::pending().await,
        }
    }

    /// What the hub is doing at this moment, without waiting for the next look.
    pub async fn now(&self) -> Option<String> {
        let (ask, answer) = oneshot::channel();
        self.asks.send(ask).await.ok()?;

        task::timeout(ASK, answer).await.ok()?.ok()?
    }
}

/// The containers on the volume, without the hub's helpers.
pub fn users<'a>(volume: &str, containers: &'a [ContainerDetails]) -> Vec<&'a ContainerDetails> {
    containers
        .iter()
        .filter(|container| container.uses_volume(volume) && !container.labels.contains_key(HELPER_LABEL))
        .collect()
}

/// What changing the files means for the containers that run on them now. A database first: it
/// is the one that breaks.
pub fn warnings(users: &[&ContainerDetails], displays: &Displays) -> Vec<String> {
    let running = users.iter().filter(|container| container.state == "running");
    let (databases, others): (Vec<_>, Vec<_>) = running
        .map(|container| (Engine::detect(&container.image), *container))
        .partition(|(engine, _)| engine.is_some());
    let mut warnings: Vec<String> = databases
        .iter()
        .filter_map(|(engine, _)| *engine)
        .map(|engine| {
            format!(
                "{} runs on this volume. Changing its files now breaks it. Stop it first.",
                engine.label()
            )
        })
        .collect();
    let names: Vec<String> = others
        .iter()
        .map(|(_, container)| {
            displays
                .of(&container.name, &container.image, &container.labels)
                .name
                .unwrap_or_else(|| container.name.clone())
        })
        .collect();
    match names.as_slice() {
        [] => {}
        [one] => warnings.push(format!(
            "{one} runs on this volume: it may not expect its files to change."
        )),
        [rest @ .., last] => warnings.push(format!(
            "{} and {last} run on this volume: they may not expect their files to change.",
            rest.join(", ")
        )),
    }

    warnings
}

/// Machines whose helper image is on its way, and why it did not get there.
static FETCHES: LazyLock<Mutex<HashMap<String, Option<String>>>> = LazyLock::new(Mutex::default);

/// How the helper's image gets to a machine that has none.
pub enum Fetch {
    /// On its way. Ask again.
    Running,
    /// Said once; the next question starts another try.
    Failed(String),
}

/// Fetches the helper's image in the background, or tells how that is going. A page asks again
/// and again until its files are there.
pub fn fetch(machine: &Machine, hub: &Hub) -> laravel::Result<Fetch> {
    let mut fetches = fetches();
    match fetches.get(&machine.id) {
        Some(None) => return Ok(Fetch::Running),
        Some(Some(error)) => {
            let error = error.clone();
            fetches.remove(&machine.id);
            return Ok(Fetch::Failed(error));
        }
        None => fetches.insert(machine.id.clone(), None),
    };
    drop(fetches);

    let (machine, own) = (machine.clone(), hub.containers());
    let id = machine.id.clone();
    let started = task::background(async move {
        let fetched = machine.engine.ensure_helper(&own).await;
        match fetched {
            Ok(()) => fetches_done(&machine.id, None),
            Err(error) => fetches_done(
                &machine.id,
                Some(format!(
                    "The helper image could not be put on {}. {error}",
                    machine.name
                )),
            ),
        }

        Ok(())
    });
    if let Err(error) = started {
        fetches_done(&id, None);
        return Err(error);
    }

    Ok(Fetch::Running)
}

fn fetches_done(machine: &str, error: Option<String>) {
    let mut fetches = fetches();
    match error {
        Some(error) => fetches.insert(machine.to_owned(), Some(error)),
        None => fetches.remove(machine),
    };
}

fn fetches() -> std::sync::MutexGuard<'static, HashMap<String, Option<String>>> {
    FETCHES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A refusal in words for a page. A helper that was ended from outside made way for the hub.
pub async fn words(error: &FileError, machine: &Machine, volume: &inventory::Volume) -> laravel::Result<String> {
    Ok(match error {
        FileError::Ended => match work_now(machine, volume).await? {
            Ok(Some(work)) => wait_for(&work),
            _ => error.to_string(),
        },
        FileError::NoHelper => {
            "The helper image is not on the machine. Open the volume's files again to fetch it.".into()
        }
        FileError::Engine(OpsError::Failed { stderr, .. }) if !stderr.is_empty() => machines::cause(stderr),
        other => other.to_string(),
    })
}
