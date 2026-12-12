use laravel::inertia::{self, Page, props};
use laravel::model::create;
use laravel::prelude::*;

use crate::models::{Project, Server, Service};
use crate::support::deploys;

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
    let servers = Server::query().order_by(Server::name.asc()).get().await?;

    Ok(inertia::render("Projects/Show", props! { project, services, servers }))
}

pub async fn destroy(project: Project) -> laravel::Result<Redirect> {
    let has_services = Service::query()
        .filter(Service::project_id.eq(project.id))
        .exists()
        .await?;
    if has_services {
        inertia::flash("error", "Remove the project's services first.")?;
        return Ok(Redirect::back());
    }

    project.delete().await?;

    Ok(redirect!(index))
}
