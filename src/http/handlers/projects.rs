use laravel::db::Json;
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;

use serde_json::json;

use crate::models::{Database, GitProvider, Project, Server, Service};
use crate::support::deploys;

#[laravel::input]
#[validate(authenticated)]
pub struct ProjectForm {
    #[validate(required, max_length(100))]
    pub name: String,
    /// Comma-separated.
    #[validate(max_length(300))]
    pub tags: Option<String>,
}

pub async fn index() -> laravel::Result<Page> {
    let projects = Project::query()
        .with(Project::services)
        .order_by(Project::created_at.desc())
        .get()
        .await?;

    Ok(inertia::render("Projects/Index", props! { projects }))
}

pub async fn store(Valid(form): Valid<ProjectForm>) -> laravel::Result<Redirect> {
    let tags = Json(Project::parse_tags(form.tags.as_deref().unwrap_or_default()));
    let project = create!(Project {
        name: &form.name,
        tags: tags
    })
    .await?;

    Ok(redirect!(show, &project))
}

pub async fn show(project: Project) -> laravel::Result<Page> {
    deploys::recover().await?;
    let services = Service::query()
        .filter(Service::project_id.eq(project.id))
        .with(Service::server)
        .order_by(Service::name.asc())
        .get()
        .await?;
    let databases = Database::query()
        .filter(Database::project_id.eq(project.id))
        .with(Database::server)
        .order_by(Database::name.asc())
        .get()
        .await?;
    let services: Vec<_> = services
        .iter()
        .map(|service| {
            let mut row = json!(service);
            row["databases"] = json!(databases
                .iter()
                .filter(|database| database.service_id == Some(service.id))
                .map(|database| json!({ "uuid": database.uuid, "engine": database.engine, "version": database.version }))
                .collect::<Vec<_>>());
            row
        })
        .collect();
    let databases: Vec<_> = databases
        .into_iter()
        .filter(|database| database.service_id.is_none())
        .collect();
    let servers = Server::placeable().await?;
    let git_providers: Vec<_> = GitProvider::query()
        .order_by(GitProvider::name.asc())
        .get()
        .await?
        .into_iter()
        .map(|p| json!({ "uuid": p.uuid, "name": p.name }))
        .collect();

    Ok(inertia::render(
        "Projects/Show",
        props! { project, services, databases, servers, git_providers },
    ))
}

pub async fn update(mut project: Project, Valid(form): Valid<ProjectForm>) -> laravel::Result<Redirect> {
    let tags = Json(Project::parse_tags(form.tags.as_deref().unwrap_or_default()));
    update!(project {
        name: form.name,
        tags: tags
    })
    .await?;

    Ok(Redirect::back())
}

pub async fn destroy(project: Project) -> laravel::Result<Redirect> {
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

    project.delete().await?;

    Ok(redirect!(index))
}
