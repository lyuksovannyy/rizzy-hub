//! Newer images for the containers that ask for them with the label `rizzy.update`. Once a night
//! the hub asks the registries, which downloads nothing, and deploys what is newer the safe way:
//! the old container goes only once the new one works.
//!
//! An update starts from what runs, never from what is saved, and changes nothing but the images
//! it names. What did not work is noted and left alone until something newer is out or somebody
//! asks for it. Containers the hub didn't start are looked at and never touched: it has no recipe
//! to make them again.

mod foreign;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;

use hub_ops::compose_edit;
use hub_ops::inventory::is_anonymous;
use hub_ops::labels::Update;
use hub_ops::rollout::is_one_shot;
use hub_ops::{ContainerDetails, Engine, Image, Stack};
use laravel::cache;
use laravel::db::{self, Json};
use laravel::model::{create, update};
use laravel::task;
use laravel::time::tz::TimeZone;
use laravel::time::{Timestamp, ToSpan};
use serde::Serialize;

pub use self::foreign::{Foreign, ForeignLook, foreign_on, look_at_foreign};
use crate::config::hub::Hub;
use crate::models::{Backup, Deployment, ImageChange, ImageUpdate, Maintenance, RolledBack, Service};
use crate::support::backup_identity::Running;
use crate::support::deploys::{self, Action, Trigger};
use crate::support::git::{self, Opened};
use crate::support::notifications::{self, Kind, Message};
use crate::support::registry::{Reference, Registry, TagDigest};
use crate::support::rollouts::{self, VersionChange};
use crate::support::{backup_plans, backups, databases, machines, nightly, operations, rollbacks};

const CUT_OFF: &str = "The hub stopped while it asked. It asks again the next night.";
const GONE: &str = "It isn't in the Compose file that runs. Deploy it, then the hub can update it.";
const PINNED: &str = "Its image is pinned to one digest.";
const NO_BACKUP: &str = "The last backup of this service failed, and an update may change its data. The hub waits for a good \
                         backup, or for you to update it.";
const MEANWHILE: &str = "The service was deployed while the hub asked. Ask again.";
const MOVED_TO_A_BAD_ONE: &str = "Its tag moved while the hub updated it, to an image that did not work here or that \
                                  somebody went back from. Nothing was updated.";
const NOT_RUNNING: &str = "It doesn't run.";

/// How often the answers of a check are written when the database can't give it its turn.
const WRITE_ATTEMPTS: u32 = 3;

/// What the hub found out about one image.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Answer {
    state: &'static str,
    digest: Option<String>,
    /// What else the found image goes by: an engine may know it by its own platform's digest.
    platforms: Vec<String>,
    version: Option<String>,
    detail: Option<String>,
}

impl Answer {
    fn unknown(why: impl Into<String>) -> Self {
        Self {
            state: "unknown",
            digest: None,
            platforms: Vec::new(),
            version: None,
            detail: Some(why.into()),
        }
    }

    fn current() -> Self {
        Self {
            state: "current",
            digest: None,
            platforms: Vec::new(),
            version: None,
            detail: None,
        }
    }
}

/// The answer about a Compose service, and what it is about.
#[derive(Clone)]
struct Seen {
    image: String,
    /// The digests that run.
    digests: Vec<String>,
    /// As in `ImageUpdate`.
    loses: Option<String>,
    answer: Answer,
}

/// The answers about a service.
#[derive(Default)]
struct Check {
    /// The ID of the deployment whose containers they speak of.
    runs: Option<u64>,
    parts: Vec<Checked>,
}

/// A checked Compose service.
struct Checked {
    row: ImageUpdate,
    from: Option<String>,
}

impl Checked {
    /// Whether the hub may install it without being asked.
    fn is_wanted(&self) -> bool {
        is_wanted(&self.row)
    }

    fn change(&self) -> Option<ImageChange> {
        Some(ImageChange {
            image: self.row.image.clone(),
            from: self.from.clone(),
            to: self.row.found_digest.clone()?,
            version: self.row.found_version.clone(),
        })
    }
}

fn is_wanted(row: &ImageUpdate) -> bool {
    row.is_available() && row.detail.is_none() && !row.is_held_back()
}

/// The Compose services that ask for newer images, by the saved file: the label is a wish to the
/// hub and no part of a container, so it counts from the save.
async fn wishes(service: &Service) -> laravel::Result<BTreeMap<String, Update>> {
    if !service.compose.contains(hub_ops::labels::UPDATE_LABEL) {
        return Ok(BTreeMap::new());
    }
    let env = databases::links(service).await?.with(service.variables());

    Ok(compose_edit::blocks(&service.compose, &env)
        .into_iter()
        .filter(|block| block.update != Update::Off)
        .map(|block| (block.service, block.update))
        .collect())
}

async fn rows(service: &Service) -> laravel::Result<BTreeMap<String, ImageUpdate>> {
    let rows = ImageUpdate::query()
        .filter(ImageUpdate::service_id.eq(service.id))
        .get()
        .await?;

    Ok(rows.into_iter().map(|row| (row.compose_service.clone(), row)).collect())
}

/// Whether a row still speaks of what runs: a deploy since then may have fetched what it found.
fn is_fresh(row: &ImageUpdate, current: Option<&Deployment>) -> bool {
    let Some(checked) = row.checked_at else {
        return false;
    };

    current.is_none_or(|current| {
        current.trigger.as_deref() == Some(Trigger::Update.name())
            || current.finished_at.is_none_or(|finished| checked >= finished)
    })
}

/// Asks the registries about every image of the service that wants to be updated, and keeps the
/// answers. The rows say that it was asked before the first question goes out, so a hub that dies
/// here doesn't start over all night.
async fn check(hub: &Hub, service: &Service, registry: &Registry) -> laravel::Result<Check> {
    let wishes = wishes(service).await?;
    if wishes.is_empty() {
        return Ok(Check::default());
    }
    let current = rollbacks::current(service).await?;
    let runs = current.as_ref().map(|current| current.id);
    let mut rows = rows(service).await?;
    let mut begun = Vec::new();
    for name in wishes.keys() {
        begun.push(note_asked(service, name, rows.remove(name)).await?);
    }

    let mut seen = Box::pin(look(hub, service, &wishes, current.as_ref(), registry)).await?;
    let lacks_backup = lacks_backup(service).await?;
    let mut answers = BTreeMap::new();
    for row in &begun {
        let mut seen = match &mut seen {
            Ok(seen) => seen.remove(&row.compose_service).unwrap_or_else(|| Seen {
                image: String::new(),
                digests: Vec::new(),
                loses: None,
                answer: Answer::unknown(GONE),
            }),
            Err(why) => Seen {
                image: row.image.clone(),
                digests: Vec::new(),
                loses: None,
                answer: Answer::unknown(why.as_str()),
            },
        };
        if seen.answer.state == "available" && lacks_backup {
            seen.answer.detail.get_or_insert_with(|| NO_BACKUP.to_owned());
        }
        answers.insert(row.id, seen);
    }

    let parts = db::transaction_with_attempts(WRITE_ATTEMPTS, async |_| keep_answers(service, runs, &answers).await);
    Ok(Check {
        runs,
        parts: parts.await?,
    })
}

/// Writes the answers, by the ID of their rows. The registries took their time: what a rollback or
/// an update noted meanwhile counts, and answers about containers that are no longer there don't.
async fn keep_answers(
    service: &Service,
    runs: Option<u64>,
    answers: &BTreeMap<u64, Seen>,
) -> laravel::Result<Vec<Checked>> {
    let asked = || ImageUpdate::query().filter(ImageUpdate::id.is_in(answers.keys().copied().collect::<Vec<_>>()));
    // The write comes first, so what is read after it stays true until the end.
    update!(asked() { state: "unknown" }).await?;
    let is_busy = Deployment::query()
        .filter(Deployment::service_id.eq(service.id))
        .filter(Deployment::is_unfinished())
        .exists()
        .await?;
    let current = rollbacks::current(service).await?.map(|current| current.id);
    let is_overtaken = is_busy || current != runs;

    let mut checked = Vec::new();
    for mut row in asked().order_by(ImageUpdate::compose_service.asc()).get().await? {
        let seen = answers[&row.id].clone();
        if is_overtaken {
            // As if nobody had asked, so its turn comes again.
            update!(row {
                detail: Some(MEANWHILE.to_owned()),
                checked_at: None::<Timestamp>,
            })
            .await?;
        } else {
            keep_answer(&mut row, &seen).await?;
        }
        checked.push(Checked {
            row,
            from: seen.digests.into_iter().next(),
        });
    }

    Ok(checked)
}

async fn keep_answer(row: &mut ImageUpdate, seen: &Seen) -> laravel::Result<()> {
    let Seen {
        image,
        digests,
        loses,
        answer,
    } = seen;
    let (mut failed_digests, mut failed_version) = (row.failed_digests.clone(), row.failed_version.clone());
    if answer.state == "current" {
        (failed_digests, failed_version) = (None, None);
    }
    // Both may have been noted by what the engine calls the image, and are compared by what the tag
    // leads to.
    if let (Some(Json(failed)), Some(digest)) = (&mut failed_digests, &answer.digest)
        && !failed.contains(digest)
        && answer.platforms.iter().any(|platform| failed.contains(platform))
    {
        failed.push(digest.clone());
    }
    let mut rolled_back = row.rolled_back.clone().map(|back| back.0).unwrap_or_default();
    rolled_back.forgive(digests, version_in(image).as_deref());
    if answer
        .platforms
        .iter()
        .any(|digest| rolled_back.digests.contains(digest))
    {
        rolled_back.add(answer.digest.clone(), None);
    }

    update!(row {
        image: image.chars().take(500).collect::<String>(),
        state: answer.state,
        found_digest: answer.digest.clone(),
        found_version: answer.version.clone(),
        detail: answer.detail.as_deref().map(operations::one_line),
        loses: loses.as_deref().map(operations::one_line),
        failed_digests,
        failed_version,
        rolled_back: Some(Json(rolled_back)).filter(|back| !back.0.is_empty()),
    })
    .await
}

async fn note_asked(service: &Service, name: &str, row: Option<ImageUpdate>) -> laravel::Result<ImageUpdate> {
    let Some(mut row) = row else {
        let made = create!(ImageUpdate {
            service_id: service.id,
            compose_service: name,
            image: "",
            state: "unknown",
            detail: Some(CUT_OFF.to_owned()),
            checked_at: Some(laravel::now().timestamp()),
        })
        .await;
        return match made {
            Ok(row) => Ok(row),
            // The scheduler and the web server may both ask for the first time.
            Err(error) => rows(service).await?.remove(name).ok_or(error),
        };
    };
    update!(row {
        state: "unknown",
        found_digest: None::<String>,
        found_version: None::<String>,
        detail: Some(CUT_OFF.to_owned()),
        checked_at: Some(laravel::now().timestamp()),
    })
    .await?;

    Ok(row)
}

/// What runs of these Compose services, and what their registries have. The inner error is about
/// all of them.
async fn look(
    hub: &Hub,
    service: &Service,
    wishes: &BTreeMap<String, Update>,
    current: Option<&Deployment>,
    registry: &Registry,
) -> laravel::Result<Result<BTreeMap<String, Seen>, String>> {
    let compose = match current.map(|current| deploys::what_runs(service, current)) {
        Some(Ok(compose)) => compose,
        Some(Err(why)) => return Ok(Err(why.into())),
        None => return Ok(Err(deploys::DEPLOY_ONCE.into())),
    };
    let mut then = service.clone();
    then.compose = compose;
    then.env = current.and_then(|current| current.env.clone());
    let stack = match databases::links(service).await?.stack(&then) {
        Ok(stack) => stack,
        Err(error) => return Ok(Err(format!("The hub can't read the Compose file that runs: {error}"))),
    };

    let engine = deploys::containers(service, hub).await?;
    let found = machines::answer(async {
        task::try_join!(
            engine.stack_details(&service.app_name),
            engine.images(),
            engine.can_change_restart()
        )
    });
    let (containers, images, can_change_restart) = match found.await {
        Ok(found) => found,
        Err(error) => return Ok(Err(error)),
    };
    let machine = OnMachine {
        stack: &stack,
        containers: &containers,
        can_change_restart,
    };
    let fixed = fixed_versions(service, &then).await?;

    let mut seen = BTreeMap::new();
    for part in stack.services.iter().filter(|part| wishes.contains_key(&part.name)) {
        let Some(container) = machine.running(&part.name) else {
            let answer = Answer::unknown(NOT_RUNNING);
            seen.insert(
                part.name.clone(),
                Seen {
                    image: part.image.clone(),
                    digests: Vec::new(),
                    loses: None,
                    answer,
                },
            );
            continue;
        };
        let digests = digests_of(container, &images);
        let mut answer = if part.build.is_some() {
            Answer::unknown("Its image is built from the repository. There is no newer one to look for.")
        } else {
            let fixed = fixed.get(&part.name).map(String::as_str);
            Box::pin(ask(registry, &part.image, digests, wishes[&part.name], fixed)).await
        };
        if answer.state == "available" && answer.detail.is_none() {
            answer.detail = machine.obstacle(&part.name, container);
        }
        seen.insert(
            part.name.clone(),
            Seen {
                image: part.image.clone(),
                digests: digests.to_vec(),
                loses: unnamed_volumes(container),
                answer,
            },
        );
    }

    Ok(Ok(seen))
}

/// The digests of the image the container runs. After an update that failed its tag names another.
fn digests_of<'a>(container: &ContainerDetails, images: &'a [Image]) -> &'a [String] {
    images
        .iter()
        .find(|image| image.id == container.image_id)
        .map_or(&[], |image| &image.digests)
}

/// Why the version of a Compose service can't be changed by the hub, for each it can't.
async fn fixed_versions(service: &Service, then: &Service) -> laravel::Result<BTreeMap<String, String>> {
    let env = databases::links(service).await?.with(then.variables());
    let from_repository = follows_repository(service).await?;

    Ok(compose_edit::blocks(&then.compose, &env)
        .into_iter()
        .filter_map(|block| {
            let why = match (block.version_reason.or(block.reason), from_repository) {
                (Some(why), _) => why,
                (None, true) => "Change the version in the repository, or override the file.".to_owned(),
                (None, false) => return None,
            };
            Some((block.service, why))
        })
        .collect())
}

/// Whether the service's Compose file is its repository's, so a change of it would be gone with the
/// next fetch.
async fn follows_repository(service: &Service) -> laravel::Result<bool> {
    let Some(source) = service.source() else {
        return Ok(false);
    };

    Ok(git::overrides(service)
        .await?
        .iter()
        .all(|file| file.path != source.path))
}

/// Where a container keeps what goes with it: `/data and /config`.
fn unnamed_volumes(container: &ContainerDetails) -> Option<String> {
    let places: Vec<&str> = container
        .mounts
        .iter()
        .filter(|mount| mount.kind == "volume" && is_anonymous(&mount.source))
        .map(|mount| mount.target.as_str())
        .collect();

    (!places.is_empty()).then(|| places.join(" and "))
}

/// The containers of a service on its machine.
struct OnMachine<'a> {
    stack: &'a Stack,
    containers: &'a [ContainerDetails],
    can_change_restart: bool,
}

impl OnMachine<'_> {
    fn running(&self, part: &str) -> Option<&ContainerDetails> {
        let name = self.stack.container_name(part);

        self.containers
            .iter()
            .find(|container| container.name == name && container.state == "running")
    }

    /// Why the hub doesn't replace the container without being asked.
    fn obstacle(&self, part: &str, container: &ContainerDetails) -> Option<String> {
        let down = self
            .stack
            .services
            .iter()
            .find(|other| !is_one_shot(self.stack, other) && self.running(&other.name).is_none());
        if let Some(down) = down {
            return Some(format!(
                "{} doesn't run, and an update needs all of the service.",
                down.name
            ));
        }
        if let Some(places) = unnamed_volumes(container) {
            return Some(format!(
                "{part} keeps data at {places} in a volume without a name, and an update deletes that. The hub only does \
                 it when you ask."
            ));
        }
        let writes = container
            .mounts
            .iter()
            .any(|mount| !mount.read_only && mount.kind != "tmpfs");

        (writes && !self.can_change_restart).then(|| {
            format!(
                "{part} keeps data, and Podman before 5.1 can't switch such a container safely if the machine \
                 restarts. Update it by hand."
            )
        })
    }
}

/// Holds the image a container runs, by its `digests`, against its registry. `fixed` says why its
/// version can't be changed. A question that got no answer never says "up to date".
async fn ask(registry: &Registry, image: &str, digests: &[String], wish: Update, fixed: Option<&str>) -> Answer {
    if image.starts_with("localhost/") {
        return Answer::unknown("Its image was made on the machine, so no registry has a newer one.");
    }
    if image.contains('@') {
        return Answer::unknown(PINNED);
    }
    let Some(reference) = Reference::parse(image) else {
        return Answer::unknown(format!("The hub can't read the name of its image, {image}."));
    };

    compare(registry, &reference, image, digests, wish, fixed)
        .await
        .unwrap_or_else(|error| Answer::unknown(format!("Could not check: {error}.")))
}

async fn compare(
    registry: &Registry,
    reference: &Reference,
    image: &str,
    digests: &[String],
    wish: Update,
    fixed: Option<&str>,
) -> Result<Answer, String> {
    let at_tag = registry.digest_of(reference, digests).await?;
    let is_current = at_tag.is_among(digests);
    // An image made or tagged by hand has a digest too.
    if !is_current && !knows_any(registry, reference, digests).await? {
        return Ok(Answer::unknown(format!(
            "This image was not pulled from {}, so there is nothing to compare it with.",
            reference.host()
        )));
    }
    let newer = match newer_version(registry, reference, image, wish).await {
        Err(error) if is_current => return Err(error),
        newer => newer.unwrap_or_default(),
    };
    let available = |found: TagDigest, version: Option<String>, detail: Option<String>| Answer {
        state: "available",
        digest: Some(found.digest),
        platforms: found.platforms,
        version,
        detail,
    };

    if let Some(version) = newer
        && (fixed.is_none() || is_current)
    {
        let tagged = Reference {
            tag: Some(version.clone()),
            ..reference.clone()
        };
        let there = registry.digest_of(&tagged, digests).await?;
        let name = reference.name().rsplit('/').next().unwrap_or_default();
        let detail = fixed.map(|why| format!("{name} {version} is out. {why}"));
        return Ok(available(there, Some(version), detail));
    }

    Ok(match is_current {
        true => Answer::current(),
        false => available(at_tag, None, None),
    })
}

async fn knows_any(registry: &Registry, image: &Reference, digests: &[String]) -> Result<bool, String> {
    for digest in digests {
        if registry.knows(image, digest).await? {
            return Ok(true);
        }
    }

    Ok(false)
}

async fn newer_version(
    registry: &Registry,
    reference: &Reference,
    image: &str,
    wish: Update,
) -> Result<Option<String>, String> {
    let Some(tag) = reference.tag.as_deref().filter(|_| wish == Update::Patch) else {
        return Ok(None);
    };
    // PostgreSQL's versions have two parts, and the second is the patch.
    let parts = if Engine::detect(image) == Some(Engine::Postgres) {
        2
    } else {
        3
    };
    if Version::parse(tag).is_none_or(|version| version.numbers.len() < parts) {
        return Ok(None);
    }

    Ok(newest_patch(tag, &registry.tags(reference).await?))
}

/// The tag of an image when it is a full version.
fn version_in(image: &str) -> Option<String> {
    let tag = Reference::parse(image)?.tag?;

    Version::parse(&tag).is_some().then_some(tag)
}

/// `v1.27.3-alpine`, taken apart.
#[derive(Debug, PartialEq, Eq)]
struct Version<'a> {
    prefix: &'a str,
    numbers: Vec<&'a str>,
    suffix: &'a str,
}

impl<'a> Version<'a> {
    fn parse(tag: &'a str) -> Option<Self> {
        let (prefix, rest) = tag.strip_prefix('v').map_or(("", tag), |rest| ("v", rest));
        let (numbers, suffix) = match rest.find('-') {
            Some(at) => rest.split_at(at),
            None => (rest, ""),
        };
        let numbers: Vec<&str> = numbers.split('.').collect();
        let is_number = |part: &&str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
        let is_plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '-');

        (numbers.len() > 1 && numbers.iter().all(is_number) && suffix != "-" && suffix.chars().all(is_plain)).then_some(
            Self {
                prefix,
                numbers,
                suffix,
            },
        )
    }

    /// The last number, if everything before and after it is the same in `other`.
    fn patch_beside(&self, other: &Self) -> Option<u64> {
        let (last, line) = self.numbers.split_last()?;
        let (_, others) = other.numbers.split_last()?;

        (self.prefix == other.prefix && self.suffix == other.suffix && line == others)
            .then(|| last.parse().ok())
            .flatten()
    }
}

/// The highest version that differs from `tag` only in a higher last number.
fn newest_patch(tag: &str, tags: &[String]) -> Option<String> {
    let version = Version::parse(tag)?;
    let own = version.patch_beside(&version)?;

    tags.iter()
        .filter_map(|tag| Some((Version::parse(tag)?.patch_beside(&version)?, tag)))
        .filter(|(patch, _)| *patch > own)
        .max()
        .map(|(_, tag)| tag.clone())
}

/// Checks and updates everything whose turn it is. For the scheduler, every quarter of an hour:
/// what was done tonight is on the rows, so it is done once.
pub async fn run_due(hub: &Hub) -> laravel::Result<()> {
    let tz = hub.timezone();
    let mut maintenance = Maintenance::current().await?;
    let now = laravel::now();
    let Some(night) =
        nightly::window(maintenance.updates_hour, &now, &tz).filter(|night| night.contains(&now.timestamp()))
    else {
        return Ok(());
    };

    let registry = Registry::new();
    if maintenance.updates_checked_at.is_none_or(|at| at < night.start) {
        update!(maintenance {
            updates_checked_at: Some(now.timestamp())
        })
        .await?;
        Box::pin(look_at_foreign(hub, &registry)).await?;
    }

    let services = Service::query()
        .filter(Service::status.eq("running"))
        .order_by(Service::id.asc())
        .pluck(Service::id)
        .await?;
    for id in services {
        if !night.contains(&laravel::now().timestamp()) {
            break;
        }
        // One that can't be updated keeps nobody else from it.
        if let Err(error) = Box::pin(tonight(hub, id, &night, &registry, &tz)).await {
            tracing::error!(service = id, %error, "A service could not be checked for newer images");
        }
    }

    Ok(())
}

async fn tonight(
    hub: &Hub,
    id: u64,
    night: &Range<Timestamp>,
    registry: &Registry,
    tz: &TimeZone,
) -> laravel::Result<()> {
    // The ones before it may have taken an hour...
    let Some(service) = Service::find(id).await?.filter(|service| service.status == "running") else {
        return Ok(());
    };
    let wishes = wishes(&service).await?;
    if wishes.is_empty() || deploys::busy(&service).await? || awaits_backup(&service, night, tz).await? {
        return Ok(());
    }

    let current = rollbacks::current(&service).await?;
    let rows = rows(&service).await?;
    let mine = || wishes.keys().map(|name| rows.get(name));
    let is_checked =
        mine().all(|row| row.is_some_and(|row| row.checked_at >= Some(night.start) && is_fresh(row, current.as_ref())));
    let is_tried = mine().flatten().any(|row| row.tried_at >= Some(night.start));
    if is_checked && (is_tried || !mine().flatten().any(is_wanted)) {
        return Ok(());
    }

    let Check { runs, parts } = check(hub, &service, registry).await?;
    if is_tried {
        return Ok(());
    }
    let wanted: Vec<Checked> = parts.into_iter().filter(Checked::is_wanted).collect();
    let changes = changes(&wanted);
    if changes.is_empty() {
        return Ok(());
    }
    // Somebody was faster. Nothing is noted, so its turn comes again.
    let Some(deployment) = claim(&service, runs, changes).await? else {
        return Ok(());
    };
    for Checked { mut row, .. } in wanted {
        update!(row {
            tried_at: Some(laravel::now().timestamp())
        })
        .await?;
    }

    deploys::running(deployment.id, Action::Deploy, hub.clone()).await
}

/// Claims an update for what a check of the deployment `runs` came to. `None` when it no longer holds:
/// something else runs or is going on, or somebody switched updates off meanwhile.
async fn claim(
    service: &Service,
    runs: Option<u64>,
    changes: BTreeMap<String, ImageChange>,
) -> laravel::Result<Option<Deployment>> {
    let (Some(runs), Some(saved)) = (runs, Service::find(service.id).await?) else {
        return Ok(None);
    };
    let wishes = wishes(&saved).await?;
    let is_wished = |(name, change): (&String, &ImageChange)| match wishes.get(name) {
        Some(Update::Patch) => true,
        Some(Update::SameTag) => change.version.is_none(),
        Some(Update::Off) | None => false,
    };
    if !changes.iter().all(is_wished) {
        return Ok(None);
    }

    deploys::claim_update(service, runs, changes).await
}

fn changes(checked: &[Checked]) -> BTreeMap<String, ImageChange> {
    checked
        .iter()
        .filter_map(|checked| Some((checked.row.compose_service.clone(), checked.change()?)))
        .collect()
}

/// Whether tonight's backup of the service is still to be made: an update waits for it, because
/// only a backup brings back data that a new version changed.
async fn awaits_backup(service: &Service, night: &Range<Timestamp>, tz: &TimeZone) -> laravel::Result<bool> {
    let plan = backup_plans::load(service).await?;
    if !plan.enabled || !backups::has_destinations().await? {
        return Ok(false);
    }
    let last = last_backup(service).await?.map(|backup| backup.created_at);
    let now = laravel::now();
    let hour = plan.settings.hour;
    let is_open = nightly::window(hour, &now, tz).is_some_and(|window| window.contains(&now.timestamp()));
    let begins = match is_open {
        true => Some(now.timestamp()),
        false => nightly::window(hour, &now.saturating_add(24.hours()), tz)
            .map(|next| next.start)
            .filter(|start| *start < night.end),
    };
    let is_due = begins.is_some_and(|at| {
        let at = at.to_zoned_datetime(tz.clone());
        backups::is_due(&plan.settings.schedule, hour, last, &at, tz)
    });

    Ok(is_due && keeps_data(service).await?)
}

async fn last_backup(service: &Service) -> laravel::Result<Option<Backup>> {
    Backup::query()
        .filter(Backup::service_id.eq(service.id))
        .filter(Backup::was_made_here())
        .order_by(Backup::id.desc())
        .first()
        .await
}

/// Whether the service has something a backup would hold.
async fn keeps_data(service: &Service) -> laravel::Result<bool> {
    Ok(Running::of(service)
        .await?
        .is_ok_and(|running| !running.stack.backed_up_volumes().is_empty()))
}

/// Whether the service is backed up and the last attempt failed, so nothing would bring back data
/// as it is now.
async fn lacks_backup(service: &Service) -> laravel::Result<bool> {
    let has_failed = last_backup(service)
        .await?
        .is_some_and(|backup| backup.status == "failed");

    Ok(has_failed && backup_plans::load(service).await?.enabled && keeps_data(service).await?)
}

/// Checks one service because somebody asked. Answers false when nothing in it asks for updates.
pub async fn check_now(hub: &Hub, service: &Service) -> laravel::Result<bool> {
    let checked = Box::pin(check(hub, service, &Registry::new())).await?;

    Ok(!checked.parts.is_empty())
}

/// Says that every service is being checked. Written again before each, so it outlives a hub that
/// was cut off only for a while.
const CHECKING: &str = "image-checks:running";
const CHECKING_MINUTES: i64 = 5;

pub async fn is_checking() -> bool {
    cache::has(CHECKING).await.unwrap_or(false)
}

/// Checks every service, and every machine's other containers, because somebody asked. Answers
/// false when that is being done already.
pub async fn check_all(hub: &Hub) -> laravel::Result<bool> {
    if !cache::add(CHECKING, true, CHECKING_MINUTES.minutes()).await? {
        return Ok(false);
    }
    let outcome = Box::pin(ask_about_all(hub)).await;
    cache::forget(CHECKING).await?;

    outcome.map(|()| true)
}

async fn ask_about_all(hub: &Hub) -> laravel::Result<()> {
    let registry = Registry::new();
    let mut maintenance = Maintenance::current().await?;
    update!(maintenance {
        updates_checked_at: Some(laravel::now().timestamp())
    })
    .await?;
    for service in Service::query().order_by(Service::id.asc()).get().await? {
        cache::put(CHECKING, true, CHECKING_MINUTES.minutes()).await?;
        // One in the middle of a deploy has nothing to compare yet.
        if deploys::unfinished(&service).await? {
            continue;
        }
        if let Err(error) = Box::pin(check(hub, &service, &registry)).await {
            tracing::error!(service = service.id, %error, "A service could not be checked for newer images");
        }
    }

    Box::pin(look_at_foreign(hub, &registry)).await
}

/// Starts an update of these Compose services because somebody asked, also to what failed before.
/// `accepts_loss` says that he knows which data it deletes. The inner error says why there is none.
pub async fn start(
    hub: &Hub,
    service: &Service,
    names: &[String],
    accepts_loss: bool,
) -> laravel::Result<Result<Deployment, String>> {
    if deploys::busy(service).await? {
        return Ok(Err(deploys::busy_message(service).await?.to_owned()));
    }

    let Check { runs, parts } = Box::pin(check(hub, service, &Registry::new())).await?;
    let checked: Vec<Checked> = parts
        .into_iter()
        .filter(|checked| names.contains(&checked.row.compose_service))
        .collect();
    let fixed = match checked.iter().any(|checked| checked.row.found_version.is_some()) {
        true => fixed_now(service).await?,
        false => BTreeSet::new(),
    };
    let (ready, not): (Vec<Checked>, Vec<Checked>) = checked.into_iter().partition(|Checked { row, .. }| {
        row.is_available() && !(row.found_version.is_some() && fixed.contains(&row.compose_service))
    });
    if !accepts_loss && let Some(row) = ready.iter().map(|ready| &ready.row).find(|row| row.loses.is_some()) {
        return Ok(Err(format!(
            "Nothing was updated: it deletes what {} keeps at {}, and nobody agreed to that.",
            row.compose_service,
            row.loses.as_deref().unwrap_or_default()
        )));
    }
    let changes = changes(&ready);
    if changes.is_empty() {
        let why = not
            .first()
            .map(|Checked { row, .. }| match (row.state.as_str(), &row.detail) {
                ("current", _) => format!("{} is up to date.", row.compose_service),
                (_, Some(detail)) => format!("{} was not updated. {detail}", row.compose_service),
                _ => format!("{} was not updated.", row.compose_service),
            });
        return Ok(Err(why.unwrap_or_else(|| {
            "Nothing was updated: automatic updates are off for it.".into()
        })));
    }
    let Some(deployment) = claim(service, runs, changes).await? else {
        return Ok(Err(match deploys::busy(service).await? {
            true => deploys::busy_message(service).await?.to_owned(),
            false => "Nothing was updated: the service was changed while the hub asked. Try again.".to_owned(),
        }));
    };
    task::background(deploys::running(deployment.id, Action::Deploy, hub.clone()))?;

    Ok(Ok(deployment))
}

/// The Compose services whose version the hub can't change in the file that runs.
async fn fixed_now(service: &Service) -> laravel::Result<BTreeSet<String>> {
    let mut then = service.clone();
    if let Some(current) = rollbacks::current(service).await? {
        then.compose = current.compose.unwrap_or_default();
        then.env = current.env;
    }

    Ok(fixed_versions(service, &then).await?.into_keys().collect())
}

/// The Compose file of an update: the one that runs, with the versions it moves to.
pub(crate) fn with_versions(compose: &str, images: &BTreeMap<String, ImageChange>) -> Result<String, String> {
    let mut text = compose.to_owned();
    for (service, change) in images {
        if let Some(version) = &change.version {
            text = compose_edit::set_version(&text, service, version)
                .map_err(|why| format!("The version of {service} could not be changed. {why}"))?;
        }
    }

    Ok(text)
}

/// Holds the images an update fetched, by their `digests`, against what its check found: a tag can move
/// in between. The deployment comes back with what it really runs, so a failure and a rollback are
/// noted against that. The inner error says why it must not run.
pub(crate) async fn as_pulled(
    deployment: &Deployment,
    digests: &BTreeMap<String, Vec<String>>,
) -> laravel::Result<Result<Deployment, String>> {
    let mut images: BTreeMap<String, ImageChange> = updated(deployment)
        .map(|(name, change)| (name.clone(), change.clone()))
        .collect();
    let mut has_moved = false;
    for (name, change) in &mut images {
        let Some(digests) = digests.get(name).filter(|digests| !digests.contains(&change.to)) else {
            continue;
        };
        let Some(digest) = digests.first() else {
            continue;
        };
        let row = row_of(deployment, name).first().await?;
        // One that was found to be bad is here because somebody asked for it.
        let was_known = |row: &ImageUpdate| row.holds_back(std::slice::from_ref(&change.to));
        if row.is_some_and(|row| row.holds_back(digests) && !was_known(&row)) {
            return Ok(Err(format!("{name}: {MOVED_TO_A_BAD_ONE}")));
        }
        change.to.clone_from(digest);
        has_moved = true;
    }

    let mut deployment = deployment.clone();
    if has_moved {
        update!(deploys::owned(&deployment) {
            updated_images: Some(Json(images.clone()))
        })
        .await?;
        deployment.updated_images = Some(Json(images));
    }

    Ok(Ok(deployment))
}

/// Notes the images an update is about to run as bad, until they have shown that they aren't: a
/// hub that dies on one doesn't try it again the next night. Each is noted by all its `digests` on the
/// machine, because nobody can tell there which of them its tag leads to.
pub(crate) async fn suspect(deployment: &Deployment, digests: &BTreeMap<String, Vec<String>>) -> laravel::Result<()> {
    for (name, change) in updated(deployment) {
        let row = row_of(deployment, name);
        match &change.version {
            Some(version) => {
                update!(row {
                    failed_version: Some(version.clone())
                })
                .await?
            }
            None => {
                let mut failed = digests.get(name).cloned().unwrap_or_default();
                if !failed.contains(&change.to) {
                    failed.push(change.to.clone());
                }
                update!(row {
                    failed_digests: Some(Json(failed))
                })
                .await?
            }
        };
    }

    Ok(())
}

/// Every image of the update works.
pub(crate) async fn proven(deployment: &Deployment) -> laravel::Result<()> {
    for (name, change) in updated(deployment) {
        let image = match &change.version {
            Some(version) => change
                .image
                .rsplit_once(':')
                .map(|(name, _)| format!("{name}:{version}")),
            None => None,
        };
        update!(row_of(deployment, name) {
            image: image.unwrap_or_else(|| change.image.clone()),
            state: "current",
            found_digest: None::<String>,
            found_version: None::<String>,
            detail: None::<String>,
            failed_digests: None::<Json<Vec<String>>>,
            failed_version: None::<String>,
            checked_at: Some(laravel::now().timestamp()),
        })
        .await?;
    }

    Ok(())
}

/// Takes the mark off every image but that of `failed`, the Compose service whose new container did
/// not work. Without one it was the machine or a person, so the hub may try them all again.
pub(crate) async fn blame(deployment: &Deployment, failed: Option<&str>) -> laravel::Result<()> {
    for (name, change) in updated(deployment).filter(|(name, _)| Some(name.as_str()) != failed) {
        let row = row_of(deployment, name);
        match change.version {
            Some(_) => {
                update!(row {
                    failed_version: None::<String>
                })
                .await?
            }
            None => {
                update!(row {
                    failed_digests: None::<Json<Vec<String>>>
                })
                .await?
            }
        };
    }

    Ok(())
}

/// Notes the images a rollback leaves, so the hub doesn't install them again by itself, whatever a
/// registry says and when. `images` are those on the machine. Can be asked again.
pub(crate) async fn reject(service: &Service, rollback: &Deployment, images: &[Image]) -> laravel::Result<()> {
    let left = Deployment::query()
        .filter(Deployment::service_id.eq(service.id))
        .filter(Deployment::server_id.eq(service.server_id))
        .filter(Deployment::action.eq(Action::Deploy.name()))
        .filter(Deployment::status.eq("succeeded"))
        .filter(Deployment::id.lt(rollback.id))
        .order_by(Deployment::id.desc())
        .first()
        .await?;
    let Some(left) = left else {
        return Ok(());
    };
    let (then, now) = (rollbacks::images(&left), rollbacks::images(rollback));
    let names_then = rollbacks::image_names(service, &left).await?;
    let names_now = rollbacks::image_names(service, rollback).await?;
    let version = |names: &HashMap<String, String>, name: &String| names.get(name).and_then(|image| version_in(image));

    let mut rows = rows(service).await?;
    for (name, id) in then.iter().filter(|(name, id)| now.get(*name) != Some(*id)) {
        let on_machine = images.iter().find(|image| image.id == *id);
        let installed = updated(&left).find(|(updated, _)| *updated == name);
        let digests = on_machine
            .map(|image| image.digests.clone())
            .unwrap_or_default()
            .into_iter()
            .chain(installed.map(|(_, change)| change.to.clone()));
        let gone_from = version(&names_then, name).filter(|then| version(&names_now, name).as_ref() != Some(then));
        let row = rows.remove(name);
        let mut rolled_back = row
            .as_ref()
            .and_then(|row| row.rolled_back.clone())
            .map(|back| back.0)
            .unwrap_or_default();
        rolled_back.add(digests, gone_from);
        if rolled_back.is_empty() {
            continue;
        }
        let rolled_back: Option<Json<RolledBack>> = Some(Json(rolled_back));
        match row {
            Some(mut row) => update!(row { rolled_back }).await?,
            None => {
                create!(ImageUpdate {
                    service_id: service.id,
                    compose_service: name.as_str(),
                    image: "",
                    state: "unknown",
                    rolled_back,
                })
                .await?;
            }
        }
    }

    Ok(())
}

fn updated(deployment: &Deployment) -> impl Iterator<Item = (&String, &ImageChange)> {
    deployment
        .updated_images
        .iter()
        .filter(|_| deployment.trigger.as_deref() == Some(Trigger::Update.name()))
        .flat_map(|images| &images.0)
}

fn row_of(deployment: &Deployment, compose_service: &str) -> laravel::db::Builder<ImageUpdate> {
    ImageUpdate::query()
        .filter(ImageUpdate::service_id.eq(deployment.service_id))
        .filter(ImageUpdate::compose_service.eq(compose_service))
}

/// Writes the versions an update moved to into the saved Compose file, one tag each, and leaves every
/// other edit in it as it is. Can be asked again.
pub(crate) async fn save_versions(
    service: &Service,
    changes: &[VersionChange],
    log: &mut String,
) -> laravel::Result<()> {
    let said = db::transaction_with_attempts(rollbacks::SAVE_ATTEMPTS, async |_| {
        rollbacks::take_turn(service).await?;
        let mut said = String::new();
        patch_saved(service, changes, &mut said).await?;
        Ok(said)
    });
    log.push_str(&said.await?);

    Ok(())
}

async fn patch_saved(service: &Service, changes: &[VersionChange], log: &mut String) -> laravel::Result<()> {
    let mut saved = Service::find_or_fail(service.id).await?;
    let env = databases::links(&saved).await?.with(saved.variables());
    let mut text = saved.compose.clone();
    for change in changes {
        let VersionChange { service, from, to, .. } = change;
        let version = compose_edit::blocks(&text, &env)
            .into_iter()
            .find(|block| block.service == *service)
            .filter(|block| is_of(change, block.image.as_deref()))
            .and_then(|block| block.version);
        match version {
            Some(version) if version == *to => {}
            Some(version) if version == *from => match compose_edit::set_version(&text, service, to) {
                Ok(changed) => text = changed,
                Err(why) => log.push_str(&format!(
                    "! The saved Compose file still has {service} at {from}, so the next deploy goes back to it. {why}\n"
                )),
            },
            _ => log.push_str(&format!(
                "! {service} was changed in the saved Compose file while this ran, so that stays as it is. Deploy to \
                 apply it.\n"
            )),
        }
    }
    if text == saved.compose {
        return Ok(());
    }

    if saved.source().is_none() {
        update!(saved { compose: text }).await?;
    } else if follows_repository(&saved).await? {
        log.push_str(
            "! Its Compose file is the repository's again, which has the old version. The next deploy goes back to it.\n",
        );
        return Ok(());
    } else {
        git::save_compose(&mut saved, &text, Opened::Nothing).await?;
    }
    log.push_str("▸ Saved the new version in its Compose file\n");

    Ok(())
}

/// Whether a saved image is the one that was updated, whatever its tag: a fork can have the same tags.
fn is_of(change: &VersionChange, saved: Option<&str>) -> bool {
    let (Some(updated), Some(saved)) = (change.image.as_deref(), saved) else {
        return change.image.is_none();
    };

    match (Reference::parse(updated), Reference::parse(saved)) {
        (Some(updated), Some(saved)) => updated.registry == saved.registry && updated.repository == saved.repository,
        _ => updated == rollouts::without_tag(saved),
    }
}

/// Tells that an update worked. One that failed is told of like any other deploy.
pub(crate) async fn tell(deployment: &Deployment, service: &Service) -> laravel::Result<()> {
    let images: Vec<(&String, &ImageChange)> = updated(deployment).collect();
    if images.is_empty() {
        return Ok(());
    }
    let names: Vec<&str> = images.iter().map(|(name, _)| name.as_str()).collect();
    let verb = if names.len() == 1 { "was" } else { "were" };
    let body: Vec<String> = images
        .iter()
        .map(|(name, change)| match &change.version {
            Some(version) => {
                let tag = rollouts::tag_of(&change.image).map(|tag| format!(":{tag}"));
                let image = tag.and_then(|tag| change.image.strip_suffix(&tag));
                format!("{name} runs {}:{version} now.", image.unwrap_or(&change.image))
            }
            None => format!("{name} runs the newest {} now.", change.image),
        })
        .collect();
    notifications::send(Message {
        kind: Kind::Deploys,
        status: "ok",
        title: format!("{}: {} {verb} updated", service.name, names.join(", ")),
        body: Some(body.join(" ")),
        path: Some(format!("/services/{}?tab=deployments", service.uuid)),
    })
    .await?;

    Ok(())
}

/// How a Compose service stands, for the pages.
#[derive(Debug, Clone, Serialize)]
pub struct Standing {
    pub state: String,
    pub image: Option<String>,
    /// The newer version that is out, when its tag changes too.
    pub version: Option<String>,
    pub detail: Option<String>,
    /// It did not work or was rolled back, so the hub waits for another.
    pub held_back: bool,
    /// Why nobody can install it from here.
    pub blocked: bool,
    /// The places whose data an update deletes.
    pub loses: Option<String>,
    /// None before the first answer, and again after a deploy.
    pub checked_at: Option<Timestamp>,
}

/// Of every Compose service that asks for updates.
pub async fn standings(service: &Service) -> laravel::Result<BTreeMap<String, Standing>> {
    let wishes = wishes(service).await?;
    if wishes.is_empty() {
        return Ok(BTreeMap::new());
    }
    let current = rollbacks::current(service).await?;
    let mut rows = rows(service).await?;
    let fixed = match rows.values().any(|row| row.found_version.is_some()) {
        true => fixed_now(service).await?,
        false => BTreeSet::new(),
    };

    Ok(wishes
        .into_keys()
        .map(|name| {
            let row = rows.remove(&name).filter(|row| is_fresh(row, current.as_ref()));
            let standing = match row {
                Some(row) => Standing {
                    held_back: row.is_available() && row.is_held_back(),
                    blocked: row.found_version.is_some() && fixed.contains(&name),
                    state: row.state,
                    image: Some(row.image).filter(|image| !image.is_empty()),
                    version: row.found_version,
                    detail: row.detail,
                    loses: row.loses,
                    checked_at: row.checked_at,
                },
                None => Standing {
                    state: "unknown".into(),
                    image: None,
                    version: None,
                    detail: None,
                    loses: None,
                    held_back: false,
                    blocked: false,
                    checked_at: None,
                },
            };
            (name, standing)
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn newest(tag: &str, tags: &[&str]) -> Option<String> {
        let tags: Vec<String> = tags.iter().map(|tag| (*tag).to_owned()).collect();

        newest_patch(tag, &tags)
    }

    #[test]
    fn a_newer_patch_differs_in_its_last_number_alone() {
        let tags = [
            "1.27.3",
            "1.27.4",
            "1.27.10",
            "1.28.0",
            "2.27.11",
            "1.27",
            "1.27.11-alpine",
            "v1.27.12",
            "1.27.13.1",
            "latest",
            "1.27.x",
        ];

        assert_eq!(newest("1.27.3", &tags).as_deref(), Some("1.27.10"));
        assert_eq!(newest("1.27.10", &tags), None);
        assert_eq!(newest("1.27.3-alpine", &tags).as_deref(), Some("1.27.11-alpine"));
        assert_eq!(newest("v1.27.1", &tags).as_deref(), Some("v1.27.12"));
        assert_eq!(newest("latest", &tags), None);
        assert_eq!(newest("18.1", &["18.2", "18", "19.1"]).as_deref(), Some("18.2"));
    }

    #[test]
    fn only_a_plain_version_is_taken_apart() {
        for odd in [
            "latest",
            "18",
            "1.x",
            "1..2",
            "1.2-",
            "1.2-RC1",
            "",
            "v",
            "bookworm-1.2",
        ] {
            assert_eq!(Version::parse(odd), None, "{odd}");
        }
        let version = Version::parse("v1.2.3-alpine3.20").unwrap();
        assert_eq!((version.prefix, version.suffix), ("v", "-alpine3.20"));
        assert_eq!(version.numbers, ["1", "2", "3"]);
    }
}
