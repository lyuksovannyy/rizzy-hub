use std::collections::{BTreeMap, HashMap, HashSet};

use laravel::config::Section;
use laravel::db::{self, Json, col};
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::config::backups::DEFAULTS;
use crate::config::hub::Hub;
use crate::models::{Database, Deployment, Project, Server, Service, ServiceDomain};
use crate::rules::{EntityColor, EntityIcon};
use crate::support;
use crate::support::backup_plans::{self, Plan};
use crate::support::backup_standing;
use crate::support::live_status::{LiveStatuses, Shown};
use crate::support::looks::{self, AppIcons};
use crate::support::{deploys, removals};

#[laravel::input]
#[validate(authenticated)]
pub struct ProjectForm {
    #[validate(required, max_length(100))]
    pub name: String,
    /// Comma-separated.
    #[validate(max_length(300))]
    pub tags: Option<String>,
    #[validate(max_length(200))]
    pub summary: Option<String>,
    #[validate(max_length(2000), EntityIcon)]
    pub icon: Option<String>,
    #[validate(EntityColor)]
    pub color: Option<String>,
}

/// A service without its Compose file, which lists don't show and which can be 200 KB.
#[derive(db::FromRow)]
struct ServiceLine {
    id: u64,
    project_id: u64,
    server_id: Option<u64>,
    uuid: Uuid,
    name: String,
    app_name: String,
    status: String,
    summary: Option<String>,
    icon: Option<String>,
    color: Option<String>,
    repository: Option<String>,
    git_url: Option<String>,
    branch: Option<String>,
    commit: Option<String>,
    internal_host: Option<String>,
    created_at: Timestamp,
    updated_at: Timestamp,
    /// It has no Compose file yet.
    blank: bool,
}

impl ServiceLine {
    fn shown(&self, live: &LiveStatuses) -> Shown {
        live.shown(self.server_id, &self.app_name, &self.status, self.updated_at)
    }
}

async fn service_lines(project: Option<&Project>) -> laravel::Result<Vec<ServiceLine>> {
    db::table("services")
        .select([
            "id",
            "project_id",
            "server_id",
            "uuid",
            "name",
            "app_name",
            "status",
            "summary",
            "icon",
            "color",
            "repository",
            "git_url",
            "branch",
            "commit",
            "internal_host",
            "created_at",
            "updated_at",
        ])
        .add_select([db::expr(col("compose").eq("")).alias("blank")])
        .when_some(project, |query, project| query.filter(col("project_id").eq(project.id)))
        .order_by("name")
        .order_by("id")
        .get()
        .await
}

/// What a page needs to name, draw and link the machine behind each `server_id`. The hub's own
/// machine has none: `looks::this_machine` is sent beside it.
async fn machines() -> laravel::Result<HashMap<u64, Value>> {
    let servers = Server::query().get().await?;

    Ok(servers
        .iter()
        .map(|server| (server.id, looks::machine(server)))
        .collect())
}

/// Every tag in use, for the project form to pick from, with how many projects carry it. Spelled as
/// the first project does, which is how a project's own list treats two spellings.
async fn known_tags() -> laravel::Result<Vec<Value>> {
    let lists = Project::query()
        .order_by(Project::id.asc())
        .pluck(Project::tags)
        .await?;
    let mut known: BTreeMap<String, (String, usize)> = BTreeMap::new();
    for tag in lists.into_iter().flat_map(|tags| tags.0) {
        known.entry(tag.to_lowercase()).or_insert((tag, 0)).1 += 1;
    }

    Ok(known
        .into_values()
        .map(|(tag, count)| json!({ "tag": tag, "count": count }))
        .collect())
}

pub async fn index() -> laravel::Result<Page> {
    // The page asks again while something is being done, so what was cut off has to end...
    deploys::recover().await?;
    let machines = machines().await?;
    let live = LiveStatuses::load().await?;
    let app_icons = AppIcons::load().await?;
    let busy: HashSet<u64> = Deployment::query()
        .filter(Deployment::is_unfinished())
        .pluck(Deployment::service_id)
        .await?
        .into_iter()
        .collect();
    let mut services: HashMap<u64, Vec<Value>> = HashMap::new();
    for service in service_lines(None).await? {
        services.entry(service.project_id).or_default().push(json!({
            "uuid": service.uuid,
            "name": service.name,
            "icon": app_icons.or_own(service.id, service.icon.as_deref()),
            "color": service.color,
            "status": service.shown(&live).status,
            // A deploy that waits doesn't show in the status yet...
            "busy": busy.contains(&service.id),
            "server": service.server_id.and_then(|id| machines.get(&id)),
        }));
    }
    let mut followers = backup_plans::followers().await?;
    // Databases inside a Compose file go with their service...
    let standalone = Database::query()
        .filter(Database::service_id.is_null())
        .pluck(Database::project_id)
        .await?;
    let projects: Vec<_> = Project::query()
        .order_by(Project::created_at.desc())
        .get()
        .await?
        .into_iter()
        .map(|project| {
            json!({
                "uuid": project.uuid,
                "name": project.name,
                "tags": project.tags,
                "summary": project.summary,
                "icon": project.icon,
                "color": project.color,
                "services": services.remove(&project.id).unwrap_or_default(),
                "databases": standalone.iter().filter(|id| **id == project.id).count(),
                "backup_enabled": project.backup_enabled,
                "backup_schedule": project.backup_schedule,
                "backup_hour": project.backup_hour,
                "backup_keep": project.backup_keep,
                "backup_followers": followers.remove(&project.id).unwrap_or_default(),
                "created_at": project.created_at,
                "updated_at": project.updated_at,
            })
        })
        .collect();

    Ok(inertia::render(
        "Projects/Index",
        props! { projects, known_tags => known_tags().await?, this_machine => looks::this_machine().await? },
    ))
}

pub async fn store(Valid(form): Valid<ProjectForm>) -> laravel::Result<Redirect> {
    let tags = Json(Project::parse_tags(form.tags.as_deref().unwrap_or_default()));
    let project = create!(Project {
        name: &form.name,
        tags,
        summary: form.summary,
        icon: form.icon,
        color: form.color,
        backup_enabled: DEFAULTS.enabled,
        backup_schedule: DEFAULTS.schedule,
        backup_hour: DEFAULTS.hour,
        backup_keep: DEFAULTS.keep,
    })
    .await?;

    Ok(redirect!(show, &project))
}

pub async fn show(hub: Section<Hub>, project: Project) -> laravel::Result<Page> {
    deploys::recover().await?;
    let machines = machines().await?;
    let live = LiveStatuses::load().await?;
    let app_icons = AppIcons::load().await?;
    let lines = service_lines(Some(&project)).await?;
    let ids: Vec<u64> = lines.iter().map(|service| service.id).collect();
    let plans = backup_plans::in_project(&project).await?;
    let mut backups = backup_standing::in_project(&project, &hub.timezone()).await?;
    let following: Vec<u64> = ids
        .iter()
        .filter(|id| plans.get(id).is_some_and(|plan| plan.inherits))
        .copied()
        .collect();
    let kept = backup_plans::kept(&following).await?;
    let backup_followers: Vec<usize> = following
        .iter()
        .map(|id| kept.get(id).copied().unwrap_or_default())
        .collect();
    let mut last_deploys = last_deploys(&ids).await?;
    let mut domains = ServiceDomain::query()
        .filter(ServiceDomain::service_id.is_in(ids))
        // Every service has its own .internal name; only the ones somebody attached say something...
        .filter(ServiceDomain::managed.eq(false))
        .get()
        .await?;
    ServiceDomain::by_reach(&mut domains);
    let databases = Database::query()
        .filter(Database::project_id.eq(project.id))
        .order_by(Database::name.asc())
        .get()
        .await?;

    let services: Vec<_> = lines
        .into_iter()
        .map(|service| {
            let own: Vec<_> = domains
                .iter()
                .filter(|domain| domain.service_id == Some(service.id))
                .collect();
            let hostnames: Vec<_> = own.iter().map(|domain| &domain.hostname).collect();
            let address = own
                .iter()
                .find(|domain| domain.protocol == "http")
                .map(|domain| &domain.hostname);
            let engines: Vec<_> = databases
                .iter()
                .filter(|database| database.service_id == Some(service.id))
                .map(|database| &database.engine)
                .collect();
            let shown = service.shown(&live);
            json!({
                "uuid": service.uuid,
                "name": service.name,
                "app_name": service.app_name,
                "summary": service.summary,
                "icon": app_icons.or_own(service.id, service.icon.as_deref()),
                // What the form edits: the person's own choice, and what stands in for a missing one.
                "own_icon": service.icon,
                "app_icon": app_icons.of(service.id),
                "color": service.color,
                "status": shown.status,
                "seen": shown.seen,
                "server": service.server_id.and_then(|id| machines.get(&id)),
                "repository": service.repository.as_ref().or(service.git_url.as_ref()),
                "branch": service.branch,
                "commit": service.commit,
                "internal_host": service.internal_host,
                "backup_schedule": plans.get(&service.id).map(Plan::schedule),
                "backup": backups.remove(&service.id),
                "domains": hostnames,
                "address": address,
                "engines": engines,
                "last_deploy": last_deploys.remove(&service.id),
                "blank": service.blank,
                "created_at": service.created_at,
                "updated_at": service.updated_at,
            })
        })
        .collect();
    let managed: Vec<_> = databases.iter().filter(|database| database.is_managed()).collect();
    let mut verdicts = backup_standing::of_databases(&managed, &hub.timezone()).await?;
    let databases: Vec<_> = managed
        .into_iter()
        .map(|database| {
            let shown = live.of_database(database);
            json!({
                "uuid": database.uuid,
                "name": database.name,
                "engine": database.engine,
                "version": database.version,
                "status": shown.status,
                "seen": shown.seen,
                "server": database.server_id.and_then(|id| machines.get(&id)),
                "container": database.container,
                "backup_schedule": database.backup_schedule,
                "backup": verdicts.remove(&database.id),
                "created_at": database.created_at,
            })
        })
        .collect();
    let servers: Vec<_> = Server::placeable()
        .await?
        .into_iter()
        .map(|server| json!({ "uuid": server.uuid, "name": server.name }))
        .collect();
    let engines = support::databases::engines();

    Ok(inertia::render(
        "Projects/Show",
        props! {
            project,
            services,
            databases,
            servers,
            engines,
            backup_followers,
            known_tags => known_tags().await?,
            this_machine => looks::this_machine().await?,
        },
    ))
}

/// How the newest deploy of each service ended, by service, without its log.
async fn last_deploys(services: &[u64]) -> laravel::Result<HashMap<u64, Value>> {
    let newest: Vec<u64> = db::table("deployments")
        .select([col("id").max()])
        .filter(col("service_id").is_in(services.to_vec()) & col("action").eq("deploy"))
        .group_by(["service_id"])
        .get()
        .await?;
    let deploys: Vec<(u64, String, Timestamp)> = db::table("deployments")
        .select(["service_id", "status", "created_at"])
        .filter(col("id").is_in(newest))
        .get()
        .await?;

    Ok(deploys
        .into_iter()
        .map(|(service, status, at)| (service, json!({ "status": status, "at": at })))
        .collect())
}

pub async fn update(mut project: Project, Valid(form): Valid<ProjectForm>) -> laravel::Result<Redirect> {
    let tags = Json(Project::parse_tags(form.tags.as_deref().unwrap_or_default()));
    update!(project {
        name: form.name,
        tags,
        summary: form.summary,
        icon: form.icon,
        color: form.color,
    })
    .await?;

    Ok(Redirect::back())
}

pub async fn destroy(project: Project, request: Request) -> laravel::Result<Redirect> {
    let has_services = Service::query()
        .filter(Service::project_id.eq(project.id))
        .exists()
        .await?;
    let has_databases = Database::query()
        .filter(Database::project_id.eq(project.id))
        .exists()
        .await?;
    if has_services || has_databases {
        inertia::flash("error", "Remove the project's services and databases first.")?;
        return Ok(Redirect::back());
    }

    let uuid = project.uuid;
    project.delete().await?;

    Ok(removals::return_to(&request, uuid, redirect!(index)))
}
