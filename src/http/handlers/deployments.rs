use laravel::config::Section;
use laravel::db::{self, Builder};
use laravel::inertia::{self, Page, props};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::tz::TimeZone;
use serde_json::{Value, json};

use crate::config::hub::Hub;
use crate::http::handlers::operation_logs::{failure, reason};
use crate::models::{Deployment, Project, Service};
use crate::support::deploys;
use crate::support::lists::{ListQuery, Paged, alphabetical, day_of};

const STATUSES: [&str; 5] = ["running", "queued", "waiting", "failed", "succeeded"];

#[derive(db::FromRow)]
struct Row {
    uuid: Uuid,
    action: String,
    status: String,
    trigger: Option<String>,
    failure: Option<String>,
    created_at: Timestamp,
    finished_at: Option<Timestamp>,
    service_uuid: Uuid,
    service_name: String,
    project_uuid: Uuid,
    project_name: String,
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
        .search(|word| Service::name.contains(word) | Project::name.contains(word))
        .multi("status", |status| Some(Deployment::status.eq(status)))
        .multi("action", |action| Some(Deployment::action.eq(action)))
        .multi("trigger", |trigger| Some(Deployment::trigger.eq(trigger)))
        .multi("project", |project| {
            project.parse::<Uuid>().ok().map(|uuid| Project::uuid.eq(uuid))
        })
        .date("created", Deployment::created_at, tz)
        .sortable_text("service", "services.name")
        .sortable_text("project", "projects.name")
        .sortable("action", Deployment::action)
        .sortable("status", Deployment::status)
        .sortable("created", Deployment::created_at)
        .group_by_day("day", Deployment::created_at, tz)
        .group_by_named::<Uuid>("project", Project::uuid, "projects.name")
        .group_by_named::<Uuid>("service", Service::uuid, "services.name")
        .group_by::<String>("status", Deployment::status, STATUSES)
        .initially("-created", group)
        .rows::<Row>(
            Deployment::id,
            (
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
            ),
        )
        .await?;

    Ok(page.map(|row| {
        json!({
            "uuid": row.uuid,
            "action": row.action,
            "status": row.status,
            "trigger": row.trigger,
            "reason": reason(row.failure.as_deref()),
            "created_at": row.created_at,
            "finished_at": row.finished_at,
            "day": day_of(row.created_at, tz),
            "service": { "uuid": row.service_uuid, "name": row.service_name },
            "project": { "uuid": row.project_uuid, "name": row.project_name },
        })
    }))
}
