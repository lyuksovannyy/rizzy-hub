use std::collections::{BTreeMap, HashMap, HashSet};

use hub_ops::compose;
use laravel::config::Section;
use laravel::db::{self, Builder, IntoSelections, Raw};
use laravel::inertia::{self, Page, props};
use laravel::prelude::Json;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::tz::TimeZone;
use serde_json::{Value, json};

use crate::config::hub::Hub;
use crate::http::handlers::operation_logs::{failed_with, failure, reason};
use crate::models::{Deployment, Project, Service, parse_env};
use crate::support::deploys;
use crate::support::lists::{ListQuery, Paged, alphabetical, day_of};
use crate::support::looks::AppIcons;
use crate::support::rollbacks::{self, Snapshot};
use crate::support::rollouts::{self, Phase};

const STATUSES: [&str; 6] = ["running", "queued", "waiting", "failed", "cancelled", "succeeded"];
/// `active` holds whatever is unfinished, so it leads the list.
const ACTIONS: [&str; 6] = ["active", "deploy", "rollback", "restore", "stop", "remove"];

#[derive(db::FromRow)]
struct Row {
    uuid: Uuid,
    action: String,
    status: String,
    trigger: Option<String>,
    failure: Option<String>,
    created_at: Timestamp,
    finished_at: Option<Timestamp>,
    commit: Option<String>,
    compose: Option<String>,
    cancelling: bool,
    current: bool,
    restores_id: Option<u64>,
    has_snapshot: bool,
    server_id: Option<u64>,
    has_images: bool,
    images_gone: bool,
    service_server_id: Option<u64>,
    service_uuid: Uuid,
    service_id: u64,
    service_name: String,
    service_icon: Option<String>,
    service_color: Option<String>,
    project_uuid: Uuid,
    project_name: String,
    project_icon: Option<String>,
    project_color: Option<String>,
}

/// Every deploy, stop and restore of the services there are. A service's rows go with it, so a
/// removal is here only until it succeeds.
pub async fn index(hub: Section<Hub>, asked: ListQuery) -> laravel::Result<Page> {
    deploys::recover().await?;
    let tz = hub.timezone();
    let active = Deployment::query().filter(Deployment::is_unfinished()).exists().await?;

    Ok(inertia::render(
        "Deployments/Index",
        props! {
            active,
            deployments => inertia::lazy(async move || {
                page(&asked, "deployments", Deployment::query(), Some("day"), &tz).await
            }),
            projects => inertia::lazy(project_choices),
        },
    ))
}

/// The projects to filter by. Two can have the same name, so the UUID tells them apart.
async fn project_choices() -> laravel::Result<Vec<Value>> {
    let [name, spelling] = alphabetical("projects.name");
    let projects = Project::query()
        .order_by(name.asc())
        .order_by(spelling.asc())
        .get()
        .await?;

    Ok(projects
        .iter()
        .map(|project| json!({ "uuid": project.uuid, "name": project.name }))
        .collect())
}

/// One page of these deployments, without their logs.
pub async fn page(
    asked: &ListQuery,
    id: &'static str,
    deployments: Builder<Deployment>,
    group: Option<&'static str>,
    tz: &TimeZone,
) -> laravel::Result<Paged<Value>> {
    let rows = deployments
        .join("services", Service::id.eq(Deployment::service_id))
        .join("projects", Project::id.eq(Service::project_id));

    let page = asked
        .list(id, rows)
        .search(|word| {
            Service::name.contains(word)
                | Project::name.contains(word)
                | Deployment::commit.contains(word)
                | failed_with("deployments", word)
        })
        .multi("status", |status| Some(Deployment::status.eq(status)))
        .multi("action", |action| {
            let rollback = Deployment::trigger.eq("rollback");
            Some(match action {
                "rollback" => rollback,
                "deploy" => {
                    Deployment::action.eq("deploy")
                        & (Deployment::trigger.is_null() | Deployment::trigger.ne("rollback"))
                }
                _ => Deployment::action.eq(action),
            })
        })
        .multi("trigger", |trigger| Some(Deployment::trigger.eq(trigger)))
        .multi("project", |project| {
            project.parse::<Uuid>().ok().map(|uuid| Project::uuid.eq(uuid))
        })
        .date("created", Deployment::created_at, tz)
        .sortable_text("service", "services.name")
        .sortable_text("project", "projects.name")
        .sortable("action", operation())
        .sortable("status", Deployment::status)
        .sortable("created", Deployment::created_at)
        .group_by_day("day", Deployment::created_at, tz)
        .group_by_named::<Uuid>("project", Project::uuid, "projects.name")
        .group_by_named::<Uuid>("service", Service::uuid, "services.name")
        .group_by::<String>("status", Deployment::status, STATUSES)
        .group_by::<String>("action", operation_group(), ACTIONS)
        .initially("-created", group)
        .rows::<Row>(Deployment::id, columns())
        .await?;
    let restored = restored(page.rows.iter().filter_map(|row| row.restores_id).collect()).await?;
    let past_cancelling = past_cancelling(&page.rows).await?;

    let app_icons = AppIcons::load().await?;

    Ok(page.map(|row| {
        let is_past_cancelling = past_cancelling.contains(&row.uuid);
        let restores = row.restores_id.and_then(|id| restored.get(&id));
        json!({
            "uuid": row.uuid,
            "action": row.action,
            "status": row.status,
            "trigger": row.trigger,
            "reason": reason(row.failure.as_deref()),
            "created_at": row.created_at,
            "finished_at": row.finished_at,
            "commit": row.commit,
            "images": image_tags(row.commit.as_deref(), row.compose.as_deref()),
            "cancelling": row.cancelling && !is_past_cancelling,
            "past_cancelling": is_past_cancelling,
            "current": row.current,
            "has_snapshot": row.has_snapshot,
            "restores": restores.map(|(uuid, created_at)| json!({ "uuid": uuid, "created_at": created_at })),
            "rollback": rollback(&row),
            "day": day_of(row.created_at, tz),
            "service": {
                "uuid": row.service_uuid,
                "name": row.service_name,
                "icon": app_icons.or_own(row.service_id, row.service_icon.as_deref()),
                "color": row.service_color,
            },
            "project": {
                "uuid": row.project_uuid,
                "name": row.project_name,
                "icon": row.project_icon,
                "color": row.project_color,
            },
        })
    }))
}

/// What a deployment was: a rollback is a deploy by its action, and the list calls it by its own name.
fn operation() -> Raw {
    db::raw!("case when deployments.trigger = 'rollback' then 'rollback' else deployments.action end")
}

/// What tells a deploy without a commit from the next one: the images its Compose file named, without
/// their registry. The variables stay sealed, so an image whose tag is in one is left out.
pub fn image_tags(commit: Option<&str>, compose: Option<&str>) -> Vec<String> {
    let compose = compose.filter(|_| commit.is_none()).unwrap_or_default();
    let mut tags: Vec<String> = Vec::new();
    for image in compose::images(compose, &BTreeMap::new()) {
        let name = image.rsplit('/').next().unwrap_or_default();
        let tag = name.split('@').next().unwrap_or_default();
        let new = !tags.iter().any(|other| other == tag);
        if new && !tag.is_empty() && !tag.starts_with(':') && !tag.contains(":-") && !tag.ends_with([':', '-']) {
            tags.push(tag.to_owned());
        }
    }

    tags
}

/// The groups of `ACTIONS`.
fn operation_group() -> Raw {
    db::raw!(
        "case when deployments.status in ('waiting', 'queued', 'running') then 'active' \
         when deployments.trigger = 'rollback' then 'rollback' else deployments.action end"
    )
}

/// Three parts, because a tuple of columns only goes so far.
fn columns() -> impl IntoSelections {
    let mut columns = (
        Deployment::uuid.expr(),
        Deployment::action.expr(),
        Deployment::status.expr(),
        Deployment::trigger.expr(),
        failure("deployments").alias("failure"),
        Deployment::created_at.expr(),
        Deployment::finished_at.expr(),
        Service::uuid.expr().alias("service_uuid"),
        Service::name.expr().alias("service_name"),
        Project::uuid.expr().alias("project_uuid"),
        Project::name.expr().alias("project_name"),
    )
        .into_selections();
    let for_rollbacks = (
        Deployment::commit.expr(),
        Deployment::compose.expr(),
        db::expr(Deployment::cancel_requested_at.is_not_null()).alias("cancelling"),
        rollbacks::is_current().alias("current"),
        Deployment::restores_id.expr(),
        db::expr(Deployment::compose.is_not_null()).alias("has_snapshot"),
        Deployment::server_id.expr(),
        db::expr(Deployment::images.is_not_null()).alias("has_images"),
        Deployment::images_gone.expr(),
        Service::server_id.expr().alias("service_server_id"),
    );
    columns.extend(for_rollbacks.into_selections());
    let looks = (
        Service::id.expr().alias("service_id"),
        Service::icon.expr().alias("service_icon"),
        Service::color.expr().alias("service_color"),
        Project::icon.expr().alias("project_icon"),
        Project::color.expr().alias("project_color"),
    );
    columns.extend(looks.into_selections());

    columns
}

/// Whether the service can return to this deployment: null where that makes no sense, else why
/// not, as far as the hub knows without asking the server.
fn rollback(row: &Row) -> Option<Value> {
    let snapshot = Snapshot {
        taken: row.has_snapshot,
        same_server: row.server_id == row.service_server_id,
        has_images: row.has_images,
        images_gone: row.images_gone,
    };

    (row.action == "deploy" && row.status == "succeeded" && !row.current)
        .then(|| json!({ "reason": snapshot.refusal() }))
}

/// The deploys among `rows` whose new containers are in service, so there is only the way forward.
async fn past_cancelling(rows: &[Row]) -> laravel::Result<HashSet<Uuid>> {
    let active: Vec<Uuid> = rows
        .iter()
        .filter(|row| row.action == "deploy" && row.status == "running")
        .map(|row| row.uuid)
        .collect();
    if active.is_empty() {
        return Ok(HashSet::new());
    }
    let held = Deployment::query()
        .filter(Deployment::uuid.is_in(active))
        .filter(Deployment::held.is_not_null())
        .get()
        .await?;

    Ok(held
        .into_iter()
        .filter(|deployment| rollouts::held(deployment).is_some_and(|held| held.phase == Phase::Commit))
        .map(|deployment| deployment.uuid)
        .collect())
}

/// The deployments that rollbacks returned to, by ID.
async fn restored(ids: Vec<u64>) -> laravel::Result<HashMap<u64, (Uuid, Timestamp)>> {
    let deployments = db::table("deployments")
        .select(["id", "uuid", "created_at"])
        .filter(Deployment::id.is_in(ids))
        .get::<(u64, Uuid, Timestamp)>()
        .await?;

    Ok(deployments.into_iter().map(|(id, uuid, at)| (id, (uuid, at))).collect())
}

/// What the deployment deployed. Of the variables only the names.
pub async fn snapshot(deployment: Deployment) -> Json<Value> {
    let variables = parse_env(deployment.env.as_deref().map(String::as_str).unwrap_or_default());

    Json(json!({
        "compose": deployment.compose,
        "commit": deployment.commit,
        "images": deployment.images,
        "variables": variables.keys().collect::<Vec<_>>(),
    }))
}
