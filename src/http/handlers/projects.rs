use laravel::inertia::{self, Page, props};
use laravel::model::create;
use laravel::prelude::*;

use hub_ops::Engine;
use serde_json::json;

use crate::models::{Database, GitProvider, Project, Proxy, Server, Service};
use crate::support::{catalog, deploys};

#[laravel::input]
#[validate(authenticated)]
pub struct NewProject {
    #[validate(required, max_length(100))]
    pub name: String,
}

pub async fn index() -> laravel::Result<Page> {
    let projects = Project::query()
        .with(Project::services)
        .order_by(Project::name.asc())
        .get()
        .await?;

    Ok(inertia::render("Projects/Index", props! { projects }))
}

pub async fn store(Valid(form): Valid<NewProject>) -> laravel::Result<Redirect> {
    let project = create!(Project { name: &form.name }).await?;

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
    let servers = Server::placeable().await?;
    let git_providers: Vec<_> = GitProvider::query()
        .order_by(GitProvider::name.asc())
        .get()
        .await?
        .into_iter()
        .map(|p| json!({ "uuid": p.uuid, "name": p.name }))
        .collect();
    let engines: Vec<_> = Engine::ALL
        .into_iter()
        .map(|e| json!({ "key": e.key(), "label": e.label(), "version": e.default_version() }))
        .collect();

    let catalog = catalog::APPS;
    let mut proxies = Vec::new();
    for proxy in Proxy::query().order_by(Proxy::id.asc()).get().await? {
        let server = Server::find_or_fail(proxy.server_id).await?;
        proxies.push(json!({ "uuid": proxy.uuid, "server": server.name }));
    }

    Ok(inertia::render(
        "Projects/Show",
        props! { project, services, databases, servers, engines, git_providers, catalog, proxies },
    ))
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
