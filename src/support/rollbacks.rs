//! Returning a service to what an earlier deploy ran. Every deploy leaves a snapshot on its row:
//! the Compose file, the variables, the commit and, once its containers are up, the ID of every
//! image. The images of a service's last good versions stay on their machine for this; a rollback
//! is a deploy that starts them by ID and fetches nothing.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use hub_ops::compose::{images_by_service, is_image_id};
use hub_ops::containers::replaced_images;
use hub_ops::{Container, Containers, ImageRemoval, Stack};
use laravel::crypt::Encrypted;
use laravel::db::{self, Json, Raw};
use laravel::model::update;
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::config::hub::Hub;
use crate::models::{Deployment, Maintenance, Server, Service, parse_env};
use crate::support::{backup_standing, catalog, databases, deploys, forgejo, machines};

/// How many deploys of a service are kept.
const KEPT_DEPLOYS: usize = 10;

/// How many deployments are searched for the variables a service has now.
const COMPARED: u64 = 50;

/// How often a save is tried when the database can't give it its turn.
pub(crate) const SAVE_ATTEMPTS: u32 = 3;

type Images = BTreeMap<String, String>;

/// What a deployment's row says about returning to it.
#[derive(Debug, Clone, Copy)]
pub struct Snapshot {
    pub taken: bool,
    pub same_server: bool,
    pub has_images: bool,
    pub images_gone: bool,
}

impl Snapshot {
    fn of(deployment: &Deployment, service: &Service) -> Self {
        Self {
            taken: deployment.compose.is_some(),
            same_server: deployment.server_id == service.server_id,
            has_images: deployment.images.is_some(),
            images_gone: deployment.images_gone,
        }
    }

    /// Why there is no way back to it, as far as the hub knows without asking the machine.
    pub fn refusal(self) -> Option<&'static str> {
        if !self.taken {
            Some("It is from before the hub kept what a rollback needs.")
        } else if !self.same_server {
            Some("The service has moved to another server since, and the images are not there.")
        } else if !self.has_images {
            Some("The hub could not read which images it ran.")
        } else if self.images_gone {
            Some(
                "Its images are gone from the server. The hub keeps those of the last good versions, as many as Settings > Maintenance says.",
            )
        } else {
            None
        }
    }
}

/// Whether a row of `deployments` is the deploy whose containers the service has now: it worked,
/// and nothing has touched the containers since.
pub fn is_current() -> Raw {
    db::raw!(
        "(deployments.action = 'deploy' and deployments.status = 'succeeded' and deployments.id = (\
         select max(latest.id) from deployments latest where latest.service_id = deployments.service_id \
         and latest.status not in ('waiting', 'queued', 'running') \
         and (latest.status = 'succeeded' or latest.changed is null or latest.changed = 1)))"
    )
}

/// The deploy whose containers the service has now, if they are all of one.
pub async fn current(service: &Service) -> laravel::Result<Option<Deployment>> {
    Deployment::query()
        .filter(Deployment::service_id.eq(service.id))
        .filter(is_current())
        .first()
        .await
}

/// The Compose services that only the saved file has, when what is saved isn't what runs. `None` while
/// both are the same, and when nothing runs that it could be compared with.
pub async fn undeployed(service: &Service) -> laravel::Result<Option<Vec<String>>> {
    let Some(current) = current(service).await? else {
        return Ok(None);
    };
    let Some(ran) = current.compose.as_deref() else {
        return Ok(None);
    };
    if ran == service.compose && changed_names(&variables(&current), &service.variables(), &service.compose).is_empty()
    {
        return Ok(None);
    }
    let ran: BTreeSet<String> = images_by_service(ran).into_iter().map(|(name, _)| name).collect();

    Ok(Some(
        images_by_service(&service.compose)
            .into_iter()
            .map(|(name, _)| name)
            .filter(|name| !ran.contains(name))
            .collect(),
    ))
}

/// Why the service can't return to this deployment, after asking its machine for the images.
/// Remembers when one is gone.
pub async fn refusal(hub: &Hub, service: &Service, to: &Deployment) -> laravel::Result<Option<String>> {
    if to.service_id != service.id || to.action != "deploy" || to.status != "succeeded" {
        return Ok(Some("Only a deploy that succeeded can be returned to.".into()));
    }
    if let Some(reason) = Snapshot::of(to, service).refusal() {
        return Ok(Some(reason.into()));
    }
    if let Some(reason) = sign_in_changed(to, service) {
        return Ok(Some(reason.into()));
    }

    let ids: Vec<String> = images(to).into_values().collect::<BTreeSet<_>>().into_iter().collect();
    let containers = deploys::containers(service, hub).await?;
    let missing = match machines::answer(containers.missing_images(&ids)).await {
        Ok(missing) => missing,
        Err(error) => {
            return Ok(Some(format!(
                "Could not ask the server whether its images are still there: {error}"
            )));
        }
    };
    for id in &missing {
        forget_image(service.server_id, id).await?;
    }

    Ok(match missing.is_empty() {
        true => None,
        false => Snapshot {
            images_gone: true,
            ..Snapshot::of(to, service)
        }
        .refusal()
        .map(str::to_owned),
    })
}

/// What a rollback would bring back, for the person about to ask for it. Of the variables only
/// the names.
#[derive(Debug, Serialize)]
pub struct Preview {
    /// Why it can't be done.
    pub reason: Option<String>,
    pub server: String,
    pub images: Vec<PreviewImage>,
    pub compose_differs: bool,
    /// The variables whose values change, come back or go.
    pub variables: Vec<String>,
    pub commit: Option<String>,
    pub current_commit: Option<String>,
    /// Where the next deploy fetches the Compose file from again.
    pub branch: Option<String>,
    /// No deployment has the Compose file and variables the service has now.
    pub undeployed: bool,
}

#[derive(Debug, Serialize)]
pub struct PreviewImage {
    pub service: String,
    pub image: Option<String>,
    pub id: String,
    /// It runs this one already.
    pub same: bool,
}

pub async fn preview(hub: &Hub, service: &Service, to: &Deployment) -> laravel::Result<Preview> {
    let reason = refusal(hub, service, to).await?;
    let running = current(service)
        .await?
        .map(|current| images(&current))
        .unwrap_or_default();
    let names = image_names(service, to).await?;
    let alike = Deployment::query()
        .filter(Deployment::service_id.eq(service.id))
        .filter(Deployment::compose.eq(service.compose.as_str()))
        .order_by(Deployment::id.desc())
        .limit(COMPARED)
        .get()
        .await?;
    let (then, now) = (variables(to), service.variables());

    Ok(Preview {
        reason,
        server: Server::machine(service.server_id)
            .await?
            .map_or_else(|| "this machine".to_owned(), |server| server.name),
        images: images(to)
            .into_iter()
            .map(|(name, id)| PreviewImage {
                image: names.get(&name).cloned(),
                same: running.get(&name) == Some(&id),
                id: id.chars().take(12).collect(),
                service: name,
            })
            .collect(),
        compose_differs: to.compose.as_deref() != Some(service.compose.as_str()),
        variables: changed_names(&then, &now, to.compose.as_deref().unwrap_or_default()),
        commit: to.commit.clone(),
        current_commit: service.commit.clone(),
        branch: service.branch.clone().filter(|_| service.source().is_some()),
        undeployed: !alike.iter().any(|kept| {
            kept.compose.as_deref() == Some(service.compose.as_str())
                && changed_names(&variables(kept), &now, &service.compose).is_empty()
        }),
    })
}

/// What the Compose file of that deploy calls the image of each service. One it can't be asked
/// about is left out.
pub(crate) async fn image_names(service: &Service, to: &Deployment) -> laravel::Result<HashMap<String, String>> {
    let mut then = service.clone();
    then.compose = to.compose.clone().unwrap_or_default();
    then.env = to.env.clone();
    let stack = databases::links(service).await?.stack(&then);

    Ok(stack
        .map(|stack| stack.services.into_iter().map(|s| (s.name, s.image)).collect())
        .unwrap_or_default())
}

pub(crate) fn images(deployment: &Deployment) -> Images {
    deployment
        .images
        .as_ref()
        .map(|images| images.0.clone())
        .unwrap_or_default()
}

fn env(deployment: &Deployment) -> &str {
    deployment.env.as_deref().map(String::as_str).unwrap_or_default()
}

fn variables(deployment: &Deployment) -> BTreeMap<String, String> {
    parse_env(env(deployment))
}

/// Why the variables of that deploy no longer fit how the service signs in.
fn sign_in_changed(then: &Deployment, service: &Service) -> Option<&'static str> {
    (variables(then).get("SSO_SLUG") != service.variables().get("SSO_SLUG")).then_some(
        "Its sign-in through Authentik was connected or disconnected since, and its old variables would undo that by halves.",
    )
}

/// Whether the hub writes this variable itself: how an app proves itself to Authentik, and in an
/// app from the catalog the addresses it listens on and is known by. That is not part of a
/// version: an old secret would lock everyone out, and an old address could be open to the world.
/// Nor is the password of Forgejo's admin, which the hub only notes down and keeps nowhere else.
fn is_the_hubs(name: &str, compose: &str) -> bool {
    let is_noted = name == forgejo::PASSWORD && !catalog::reads(compose, name);

    name.starts_with("SSO_")
        || (compose.contains("${BIND_IP}") && (is_noted || matches!(name, "BIND_IP" | "ROOT_URL" | "HUB_HOST")))
}

fn changed_names(then: &BTreeMap<String, String>, now: &BTreeMap<String, String>, compose: &str) -> Vec<String> {
    let names: BTreeSet<&String> = then.keys().chain(now.keys()).collect();

    names
        .into_iter()
        .filter(|name| !is_the_hubs(name, compose) && then.get(*name) != now.get(*name))
        .cloned()
        .collect()
}

/// The variables of `then`, with those the hub writes as they are `now`.
fn variables_for(compose: &str, then: &str, now: &str) -> String {
    let name = |line: &str| line.split_once('=').map(|(name, _)| name.trim().to_owned());
    let current: Vec<&str> = now
        .lines()
        .filter(|line| name(line).is_some_and(|name| is_the_hubs(&name, compose)))
        .collect();
    if current.is_empty() {
        return then.to_owned();
    }

    then.lines()
        .filter(|line| !current.iter().any(|theirs| name(theirs) == name(line)))
        .chain(current.iter().copied())
        .map(|line| format!("{line}\n"))
        .collect()
}

/// The Compose file, variables and commit a service has saved.
#[derive(PartialEq)]
struct Settings {
    compose: String,
    env: Option<Encrypted<String>>,
    commit: Option<String>,
}

impl Settings {
    fn of(service: &Service) -> Self {
        Self {
            compose: service.compose.clone(),
            env: service.env.clone(),
            commit: service.commit.clone(),
        }
    }

    /// What `deployment` keeps of the service it deployed.
    fn on(deployment: &Deployment) -> Self {
        Self {
            compose: deployment.compose.clone().unwrap_or_default(),
            env: deployment.env.clone(),
            commit: deployment.commit.clone(),
        }
    }

    /// Tells two of them apart. It covers the variables, so it is only ever kept encrypted.
    fn fingerprint(&self) -> String {
        let parts = [
            Some(self.compose.as_str()),
            self.env.as_deref().map(String::as_str),
            self.commit.as_deref(),
        ];
        let mut hash = Sha256::new();
        for part in parts {
            // The length keeps two parts from passing for one another.
            hash.update(part.map_or(0, |part| part.len() as u64 + 1).to_le_bytes());
            hash.update(part.unwrap_or_default());
        }

        hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
    }
}

/// A rollback under way.
pub(crate) struct Rollback<'a> {
    to: &'a Deployment,
    /// What the service had saved when it began.
    replaces: Settings,
}

impl<'a> Rollback<'a> {
    /// Gives `service` the Compose file, variables and commit of that deploy, here and not yet in
    /// the database: until its commit (`save`), a rollback that ends leaves the service as it was.
    pub(crate) async fn begin(
        service: &mut Service,
        to: &'a Deployment,
        deployment: &Deployment,
    ) -> Result<Self, String> {
        let Some(compose) = to.compose.clone() else {
            return Err("The deployment has no Compose file on record.".into());
        };
        // The hub may have written to it while the machine was asked for the images...
        service.refresh().await.map_err(|e| e.to_string())?;
        if let Some(reason) = sign_in_changed(to, service) {
            return Err(reason.into());
        }
        let replaces = Settings::of(service);
        let now = service.env.as_deref().map(String::as_str).unwrap_or_default();
        let env = variables_for(&compose, env(to), now);

        // Through the rollback's own row, which keeps them anyway and encrypts them.
        let mut deployment = deployment.clone();
        update!(deployment {
            env: Some(env).filter(|env| !env.trim().is_empty()),
        })
        .await
        .map_err(|e| e.to_string())?;
        service.compose = compose;
        service.env = deployment.env;
        service.commit = to.commit.clone();

        Ok(Self { to, replaces })
    }

    /// Makes the stack run the images that deploy ran.
    pub(crate) fn pin(&self, stack: &mut Stack) -> Result<(), String> {
        stack.pin_images(&images(self.to)).map_err(|e| e.to_string())
    }

    /// Refuses when somebody saved something else since the rollback began.
    pub(crate) async fn check(&self, service: &Service) -> Result<(), String> {
        let saved = Service::find_or_fail(service.id).await.map_err(|e| e.to_string())?;
        if Settings::of(&saved) != self.replaces {
            return Err("Its Compose file or variables were changed while this began. Roll back again.".into());
        }

        Ok(())
    }

    /// The fingerprint of what the service had saved, for `save`.
    pub(crate) fn replaces(&self) -> String {
        self.replaces.fingerprint()
    }
}

/// Saves what the service went back to, so the next deploy doesn't bring back what this one left.
/// What somebody saved since the rollback began stays instead. Can be asked again.
pub(crate) async fn save(
    service: &Service,
    deployment: &Deployment,
    replaces: &str,
    log: &mut String,
) -> Result<(), String> {
    let then = Settings::on(deployment);
    let saving = db::transaction_with_attempts(SAVE_ATTEMPTS, async |_| {
        take_turn(service).await?;
        let mut saved = Service::find_or_fail(service.id).await?;
        let now = Settings::of(&saved);
        if now == then {
            return Ok(Saving::Unneeded);
        }
        if now.fingerprint() != replaces {
            return Ok(Saving::Overtaken);
        }
        update!(saved {
            compose: then.compose.clone(),
            env: then.env.clone(),
            commit: then.commit.clone(),
        })
        .await?;

        Ok(Saving::Done(Box::new(saved)))
    });
    let saved = match saving.await.map_err(|e| e.to_string())? {
        Saving::Unneeded => return Ok(()),
        Saving::Overtaken => {
            log.push_str(
                "! Its Compose file or variables were changed while this ran, so those stay saved. Deploy to apply them.\n",
            );
            return Ok(());
        }
        Saving::Done(saved) => saved,
    };
    log.push_str("▸ Restored its Compose file and variables\n");
    if let Some(commit) = &then.commit {
        log.push_str(&format!("  commit {}\n", commit.get(..12).unwrap_or(commit)));
    }
    databases::adopt_detected(&saved).await.map_err(|e| e.to_string())?;

    Ok(())
}

enum Saving {
    /// It is saved like that already.
    Unneeded,
    /// Somebody saved something else since the rollback began.
    Overtaken,
    Done(Box<Service>),
}

/// Belongs first in a transaction that writes what depends on how the service is saved: nobody else can
/// save it until the end. It writes, without changing anything, because SQLite has no row locks.
pub(crate) async fn take_turn(service: &Service) -> laravel::Result<()> {
    let id = service.id;
    db::query!("UPDATE services SET updated_at = updated_at WHERE id = {id}")
        .update()
        .await?;

    Ok(())
}

/// Saves the Compose file and variables of a deployment as the service's own, without deploying
/// them. A service that deploys from Git keeps its Compose file, because the next deploy fetches
/// that again. `Err` says why it can't be done.
pub async fn load_settings(service: &mut Service, from: &Deployment) -> laravel::Result<Result<(), String>> {
    let Some(then) = from.compose.clone() else {
        return Ok(Err("It is from before the hub kept what was deployed.".into()));
    };
    if let Some(reason) = sign_in_changed(from, service) {
        return Ok(Err(reason.into()));
    }
    let compose = match service.source() {
        Some(_) => service.compose.clone(),
        None => then,
    };
    let now = service.env.as_deref().map(String::as_str).unwrap_or_default();
    let env = variables_for(&compose, env(from), now);

    update!(service {
        compose,
        env: Some(env).filter(|env| !env.trim().is_empty()),
    })
    .await?;
    databases::adopt_detected(service).await?;

    Ok(Ok(()))
}

/// The image every service of the stack came up on. `None`, with a line in the log, when one can't
/// be told, and then there is no way back to this deploy.
pub(crate) fn ran(found: Vec<(String, Option<String>)>, log: &mut String) -> Option<Images> {
    let mut images = Images::new();
    for (service, id) in found {
        let Some(id) = id.filter(|id| is_image_id(id)) else {
            log.push_str(&format!(
                "! Could not read which image {service} runs, so this deployment can't be returned to later.\n"
            ));
            return None;
        };
        images.insert(service, id);
    }

    Some(images)
}

#[derive(db::FromRow)]
struct Version {
    service_id: u64,
    images: Json<Images>,
}

/// The images a deployment ran, and those of them that left its machine since.
#[derive(db::FromRow)]
struct Ran {
    id: u64,
    images: Json<Images>,
    gone_images: Option<Json<Vec<String>>>,
}

fn is_gone(gone: Option<&Json<Vec<String>>>, id: &String) -> bool {
    gone.is_some_and(|gone| gone.0.contains(id))
}

/// How many good versions of a service keep their images, the one that runs included.
async fn kept_versions() -> laravel::Result<usize> {
    let maintenance = Maintenance::current().await?;

    Ok(usize::try_from(maintenance.kept_versions).unwrap_or(1).max(1))
}

/// The images on a machine (None is the hub's own) that a rollback needs, each with the name of
/// a service it is kept for. They belong to the last good versions of every service there, where
/// deploys that ran the same images count as one, or to what a rollback under way returns to, however
/// old that is. Nothing may delete them.
pub async fn kept_images(server_id: Option<u64>) -> laravel::Result<BTreeMap<String, String>> {
    let services: HashMap<u64, String> = Service::query()
        .filter(Service::server_id.eq(server_id))
        .get()
        .await?
        .into_iter()
        .map(|service| (service.id, service.name))
        .collect();
    // A deploy that is about to succeed has its images on record already.
    let versions = db::table("deployments")
        .select(["service_id", "images"])
        .filter(Deployment::service_id.is_in(services.keys().copied().collect::<Vec<_>>()))
        .filter(Deployment::server_id.eq(server_id))
        .filter(Deployment::images.is_not_null())
        .filter(Deployment::status.is_in(["succeeded", "running"]))
        .order_by(Deployment::id.desc())
        .get::<Version>()
        .await?;

    let most = kept_versions().await?;
    let mut kept: HashMap<u64, Vec<Images>> = HashMap::new();
    for version in versions {
        note_version(kept.entry(version.service_id).or_default(), &version.images.0, most);
    }

    for version in returned_to(&services, server_id).await? {
        kept.entry(version.service_id).or_default().push(version.images.0);
    }

    Ok(kept
        .into_iter()
        .flat_map(|(service, versions)| {
            let name = services[&service].clone();
            versions
                .into_iter()
                .flat_map(Images::into_values)
                .map(move |id| (id, name.clone()))
        })
        .collect())
}

/// The versions that unfinished rollbacks of these services return to. Until its containers are made,
/// nothing else holds on to the images of one.
async fn returned_to(services: &HashMap<u64, String>, server_id: Option<u64>) -> laravel::Result<Vec<Version>> {
    let targets: Vec<u64> = Deployment::query()
        .filter(Deployment::service_id.is_in(services.keys().copied().collect::<Vec<_>>()))
        .filter(Deployment::is_unfinished())
        .filter(Deployment::restores_id.is_not_null())
        .pluck(Deployment::restores_id)
        .await?
        .into_iter()
        .flatten()
        .collect();
    if targets.is_empty() {
        return Ok(Vec::new());
    }

    db::table("deployments")
        .select(["service_id", "images"])
        .filter(Deployment::id.is_in(targets))
        .filter(Deployment::server_id.eq(server_id))
        .filter(Deployment::images.is_not_null())
        .get::<Version>()
        .await
}

/// Whether a good deploy that ran `images` is the newest of one of the service's `most` last
/// versions, when asked about one deploy after the other, newest first.
fn note_version(seen: &mut Vec<Images>, images: &Images, most: usize) -> bool {
    let is_kept = seen.len() < most && !seen.contains(images);
    if is_kept {
        seen.push(images.clone());
    }

    is_kept
}

/// Why an image has to stay, given what `kept_images` said.
pub fn kept_because(kept: &BTreeMap<String, String>, id: &str) -> Option<String> {
    kept.get(id)
        .map(|service| format!("Kept so {service} can be rolled back."))
}

/// Notes that an image left a machine, so nothing offers to return to a deploy that ran it.
pub async fn forget_image(server_id: Option<u64>, id: &str) -> laravel::Result<()> {
    if !is_image_id(id) {
        return Ok(());
    }
    let named = format!("%\"{id}\"%");
    let ran_it = db::table("deployments")
        .select(["id", "images", "gone_images"])
        .filter(Deployment::server_id.eq(server_id))
        .filter(db::raw!("images like {named}"))
        .get::<Ran>()
        .await?;
    for ran in ran_it {
        let mut gone = ran.gone_images.map(|gone| gone.0).unwrap_or_default();
        if gone.iter().any(|other| other == id) {
            continue;
        }
        gone.push(id.to_owned());
        update!(Deployment::query().filter(Deployment::id.eq(ran.id)) {
            images_gone: true,
            gone_images: Some(Json(gone)),
        })
        .await?;
    }

    let fetched_it = Deployment::query()
        .filter(Deployment::server_id.eq(server_id))
        .filter(db::raw!("fetched_images like {named}"))
        .get()
        .await?;
    for mut deployment in fetched_it {
        let fetched = deployment.fetched_images.iter().flat_map(|images| &images.0);
        let left: Vec<String> = fetched.filter(|other| *other != id).cloned().collect();
        update!(deployment {
            fetched_images: Some(Json(left)).filter(|left| !left.0.is_empty())
        })
        .await?;
    }

    Ok(())
}

/// Every image the service's deployments ran, or fetched before they failed, that the hub hasn't
/// seen leave its machine.
pub async fn on_record(service: &Service) -> laravel::Result<BTreeSet<String>> {
    let ran = db::table("deployments")
        .select(["id", "images", "gone_images"])
        .filter(Deployment::service_id.eq(service.id))
        .filter(Deployment::server_id.eq(service.server_id))
        .filter(Deployment::images.is_not_null())
        .get::<Ran>()
        .await?;
    let fetched = Deployment::query()
        .filter(Deployment::service_id.eq(service.id))
        .filter(Deployment::server_id.eq(service.server_id))
        .filter(Deployment::fetched_images.is_not_null())
        .filter(!Deployment::is_unfinished())
        .pluck(Deployment::fetched_images)
        .await?;

    Ok(ran
        .into_iter()
        .flat_map(|ran| {
            let gone = ran.gone_images;
            ran.images.0.into_values().filter(move |id| !is_gone(gone.as_ref(), id))
        })
        .chain(fetched.into_iter().flatten().flat_map(|images| images.0))
        .collect())
}

/// Removes the images this deploy moved the service off, and those of its older versions, so
/// pulls and rebuilds don't fill the disk. Only those, never a prune: anything else on the machine
/// is the owner's. Whatever goes wrong here is logged and leaves the deploy succeeded.
pub(crate) async fn tidy(
    containers: &Containers,
    service: &Service,
    before: &[Container],
    after: &[Container],
    log: &mut String,
) {
    if let Err(error) = remove_old(containers, service, before, after, log).await {
        log.push_str(&format!("! Old images not removed: {error}\n"));
    }
}

async fn remove_old(
    containers: &Containers,
    service: &Service,
    before: &[Container],
    after: &[Container],
    log: &mut String,
) -> laravel::Result<()> {
    let replaced = replaced_images(before, after);
    let candidates: BTreeSet<String> = on_record(service)
        .await?
        .into_iter()
        .filter(|id| !after.iter().any(|container| container.image_id == *id))
        .chain(replaced.iter().cloned())
        .collect();

    for id in candidates {
        let short: String = id.chars().take(12).collect();
        let just_replaced = replaced.contains(&id);
        // Asked before each: another service may be on its way back to it by now.
        if kept_images(service.server_id).await?.contains_key(&id) {
            if just_replaced {
                log.push_str(&format!("▸ Kept the replaced image {short} for a rollback\n"));
            }
            continue;
        }

        let what = if just_replaced { "replaced" } else { "older" };
        match containers.remove_image(&id).await {
            Ok(ImageRemoval::Removed) => {
                log.push_str(&format!("▸ Removed the {what} image {short}\n"));
                forget_image(service.server_id, &id).await?;
            }
            Ok(ImageRemoval::Missing) => forget_image(service.server_id, &id).await?,
            Ok(ImageRemoval::Kept(_)) if just_replaced => {
                log.push_str(&format!("▸ Kept the replaced image {short}: still in use\n"));
            }
            Ok(ImageRemoval::Kept(_)) => {}
            Err(error) => log.push_str(&format!("! The {what} image {short} was not removed: {error}\n")),
        }
    }

    Ok(())
}

/// A deployment as `trim` looks at it.
#[derive(Debug, Clone, Default, db::FromRow)]
struct Past {
    id: u64,
    action: String,
    status: String,
    changed: Option<bool>,
    images: Option<Json<Images>>,
    gone_images: Option<Json<Vec<String>>>,
    fetched_images: Option<Json<Vec<String>>>,
    server_id: Option<u64>,
    restores_id: Option<u64>,
}

impl Past {
    fn is_unfinished(&self) -> bool {
        matches!(self.status.as_str(), "waiting" | "queued" | "running")
    }

    /// As in `is_current`: whether it says how the service's containers are, unless a later one does.
    fn touched_containers(&self) -> bool {
        !self.is_unfinished() && (self.status == "succeeded" || self.changed != Some(false))
    }
}

/// Deletes the service's deployments from before its last ten deploys, except those the hub still
/// goes by. `tidy` finds the images of old versions through their rows, so the newest row that names an
/// image stays until that is off the machine. What a rollback returns to is asked for again in the
/// deletion itself: one may have begun since.
pub async fn trim(service: &Service) -> laravel::Result<()> {
    // Without the logs, which are long.
    let past = db::table("deployments")
        .select([
            "id",
            "action",
            "status",
            "changed",
            "images",
            "gone_images",
            "fetched_images",
            "server_id",
            "restores_id",
        ])
        .filter(Deployment::service_id.eq(service.id))
        .order_by(Deployment::id.desc())
        .get::<Past>()
        .await?;
    let expendable = expendable(&past, service.server_id, kept_versions().await?);
    if expendable.is_empty() {
        return Ok(());
    }

    backup_standing::keep_start(service).await?;
    Deployment::query()
        .filter(Deployment::id.is_in(expendable))
        .filter(!Deployment::is_unfinished())
        .filter(Deployment::held.is_null())
        // MariaDB deletes by a question about the same table only when it is put aside first.
        .filter(db::raw!(
            "id not in (select returned.id from (select distinct restores_id as id from deployments \
             where restores_id is not null and status in ('waiting', 'queued', 'running')) returned)"
        ))
        .delete()
        .await?;

    Ok(())
}

/// Which of a service's deployments, newest first, nobody needs any more.
fn expendable(past: &[Past], server_id: Option<u64>, kept_versions: usize) -> Vec<u64> {
    let deploys = past.iter().filter(|one| one.action == "deploy");
    let Some(oldest_kept) = deploys.clone().nth(KEPT_DEPLOYS - 1).map(|one| one.id) else {
        return Vec::new();
    };
    // Without the last one that touched the containers, a Stop say, an older deploy would pass for
    // what runs. `deploys::rest_of` passes over a Stop or a removal that failed, and goes by the one
    // before it. The last good deploy says which ports the service has, whatever became of it.
    let is_failed_stop = |one: &&Past| one.status != "succeeded" && matches!(one.action.as_str(), "stop" | "remove");
    let mut needed: BTreeSet<u64> = [
        past.iter().find(|one| one.touched_containers()),
        past.iter().find(|one| one.touched_containers() && !is_failed_stop(one)),
        deploys.clone().find(|one| one.status == "succeeded"),
    ]
    .into_iter()
    .flatten()
    .map(|one| one.id)
    .collect();
    needed.extend(
        past.iter()
            .filter(|one| one.is_unfinished())
            .filter_map(|one| one.restores_id),
    );
    let mut findable: BTreeSet<&String> = BTreeSet::new();
    for one in past.iter().filter(|one| one.server_id == server_id) {
        let mut is_new = false;
        let ran = one.images.iter().flat_map(|images| images.0.values());
        let ran = ran.filter(|id| !is_gone(one.gone_images.as_ref(), id));
        let fetched = one.fetched_images.iter().flat_map(|images| &images.0);
        for id in ran.chain(fetched) {
            is_new |= findable.insert(id);
        }
        if is_new {
            needed.insert(one.id);
        }
    }
    let mut versions = Vec::new();
    let good = deploys.filter(|one| one.status == "succeeded" && one.server_id == server_id);
    needed.extend(
        good.filter(|one| {
            one.images
                .as_ref()
                .is_some_and(|images| note_version(&mut versions, &images.0, kept_versions))
        })
        .map(|one| one.id),
    );

    past.iter()
        .filter(|one| one.id < oldest_kept && !one.is_unfinished() && !needed.contains(&one.id))
        .map(|one| one.id)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn past(id: u64, action: &str, status: &str) -> Past {
        Past {
            id,
            action: action.into(),
            status: status.into(),
            changed: Some(status == "succeeded"),
            ..Past::default()
        }
    }

    fn good(id: u64, image: &str) -> Past {
        Past {
            images: Some(Json(Images::from([("web".to_owned(), image.to_owned())]))),
            ..past(id, "deploy", "succeeded")
        }
    }

    /// One whose image was removed.
    fn cleaned(id: u64, image: &str) -> Past {
        Past {
            gone_images: Some(Json(vec![image.to_owned()])),
            ..good(id, image)
        }
    }

    #[test]
    fn what_says_who_has_a_port_outlives_any_number_of_failed_deploys() {
        let refused = || (100..110).rev().map(|id| past(id, "deploy", "failed"));
        let removal = Past {
            changed: Some(true),
            ..past(4, "remove", "failed")
        };
        // From before the hub noted the images.
        let before = [past(3, "stop", "succeeded"), past(2, "deploy", "succeeded")];
        let older = [past(1, "deploy", "succeeded")];

        let all: Vec<Past> = refused().chain([removal]).chain(before).chain(older).collect();
        assert_eq!(expendable(&all, None, 3), [1]);
    }

    #[test]
    fn a_row_stays_until_the_last_of_its_images_is_gone() {
        let mut rows: Vec<Past> = (10..20).rev().map(|id| good(id, "c")).collect();
        rows.push(good(9, "b"));
        let mut two = cleaned(8, "a");
        two.images = Some(Json(Images::from([
            ("web".to_owned(), "a".to_owned()),
            ("db".to_owned(), "d".to_owned()),
        ])));
        rows.push(two);
        assert!(expendable(&rows, None, 2).is_empty(), "nothing else names the second");

        rows[11].gone_images = Some(Json(vec!["a".to_owned(), "d".to_owned()]));
        assert_eq!(expendable(&rows, None, 2), [8]);
    }

    #[test]
    fn an_image_that_could_not_be_removed_keeps_the_newest_row_that_names_it() {
        let mut rows: Vec<Past> = (10..20).rev().map(|id| good(id, "c")).collect();
        rows.extend([good(9, "b"), good(8, "a"), good(7, "a"), good(6, "c")]);
        assert_eq!(expendable(&rows, None, 2), [7, 6]);

        rows[11] = cleaned(8, "a");
        rows[12] = cleaned(7, "a");
        assert_eq!(expendable(&rows, None, 2), [8, 7, 6]);
    }

    #[test]
    fn ten_deploys_stay_and_what_is_newer_than_the_tenth() {
        let mut rows: Vec<Past> = (1..=14).rev().map(|id| good(id, "a")).collect();
        rows[3] = past(11, "stop", "succeeded");
        rows[12] = past(2, "restore", "succeeded");
        assert_eq!(expendable(&rows, None, 2), [3, 2, 1]);
        assert!(expendable(&rows[..10], None, 2).is_empty());
    }

    #[test]
    fn what_the_hub_goes_by_outlives_ten_failures() {
        let failures = |from: u64| (from..from + 10).rev().map(|id| past(id, "deploy", "failed"));
        let mut rows: Vec<Past> = failures(20).collect();
        rows.extend([
            good(9, "c"),
            good(8, "c"),
            good(7, "b"),
            cleaned(6, "a"),
            past(5, "deploy", "failed"),
        ]);
        assert_eq!(
            expendable(&rows, None, 2),
            [8, 6, 5],
            "the current one and the one before it"
        );
        // The versions of another machine are none to go back to, but the current one stays.
        assert_eq!(expendable(&rows, Some(1), 2), [8, 7, 6, 5]);

        let mut stopped = rows.clone();
        stopped.insert(10, past(10, "stop", "succeeded"));
        assert_eq!(expendable(&stopped, None, 2), [8, 6, 5]);

        assert_eq!(
            expendable(&rows, None, 1),
            [8, 6, 5],
            "with fewer to keep, 7 stays until its image is off the machine"
        );
        rows[0] = Past {
            restores_id: Some(6),
            ..past(29, "deploy", "running")
        };
        assert_eq!(expendable(&rows, None, 2), [8, 5]);
        rows[14] = past(5, "restore", "waiting");
        assert_eq!(expendable(&rows, None, 2), [8]);
    }

    #[test]
    fn a_rollback_keeps_what_the_hub_writes_itself() {
        let then = "PORT=1\nBIND_IP=0.0.0.0\nSSO_CLIENT_SECRET=old\n";
        let now = "PORT=2\nBIND_IP=10.213.7.2\nSSO_CLIENT_SECRET=new\n";

        assert_eq!(
            variables_for("ports: ['${BIND_IP}:80:80']", then, now),
            "PORT=1\nBIND_IP=10.213.7.2\nSSO_CLIENT_SECRET=new\n"
        );
        // In a Compose file of the owner's own it is a variable like any other.
        assert_eq!(
            variables_for("", then, now),
            "PORT=1\nBIND_IP=0.0.0.0\nSSO_CLIENT_SECRET=new\n"
        );
        assert_eq!(variables_for("", "A=1", "A=2"), "A=1");
    }

    #[test]
    fn a_rollback_to_before_forgejos_admin_was_made_keeps_its_password() {
        let compose = catalog::find("forgejo").expect("in the catalog").compose;
        let then = "PORT=3000\nADMIN_USERNAME=egor\n";
        let now = "PORT=3001\nADMIN_USERNAME=egor\nADMIN_PASSWORD=made-by-forgejo\n";

        assert_eq!(
            variables_for(compose, then, now),
            "PORT=3000\nADMIN_USERNAME=egor\nADMIN_PASSWORD=made-by-forgejo\n"
        );
        // An app that is started with one gets the one of that version.
        let reads_it = "ports: ['${BIND_IP}:80:80']\nenvironment: ['PASSWORD=${ADMIN_PASSWORD}']";
        assert_eq!(
            variables_for(reads_it, "ADMIN_PASSWORD=old", "ADMIN_PASSWORD=new"),
            "ADMIN_PASSWORD=old"
        );
    }

    #[test]
    fn only_the_names_of_changed_variables_are_told() {
        let then = parse_env("A=1\nB=1\nGONE=1\nSSO_URL=x");
        let now = parse_env("A=1\nB=2\nNEW=1\nSSO_URL=y");

        assert_eq!(changed_names(&then, &now, ""), ["B", "GONE", "NEW"]);
    }
}
