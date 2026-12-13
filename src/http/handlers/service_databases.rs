use hub_ops::Engine;
use laravel::inertia;
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::models::{Database, Service};

#[laravel::input]
#[validate(authenticated)]
pub struct Adoption {
    /// The Compose service that runs the database.
    #[validate(required, max_length(128))]
    pub name: String,
}

/// Starts looking after a database a service's Compose file already runs, so backups can dump
/// it. The file is never changed.
pub async fn store(service: Service, Valid(form): Valid<Adoption>) -> laravel::Result<Redirect> {
    let Ok(stack) = service.stack() else {
        invalid!(name => "Fix the Compose file first.");
    };
    let Some(compose) = stack.services.iter().find(|s| s.name == form.name) else {
        invalid!(name => "The Compose file has no such service.");
    };
    let Some(engine) = Engine::detect(&compose.image) else {
        invalid!(name => "That service doesn't run a database the hub recognises.");
    };
    let container = stack.container_name(&compose.name);
    if Database::query()
        .filter(Database::container.eq(container.as_str()))
        .exists()
        .await?
    {
        return Ok(Redirect::back());
    }

    let name = adopted_name(&service, &compose.name).await?;
    create!(Database {
        project_id: service.project_id,
        server_id: service.server_id,
        service_id: Some(service.id),
        name: &name,
        engine: engine.key(),
        version: compose.image.rsplit_once(':').map(|(_, tag)| tag.to_owned()),
        container: &container,
        database_name: None,
        username: None,
        password: None,
        root_password: None,
        log: None,
        runner: None,
    })
    .await?;
    inertia::flash(
        "toast",
        format!("{} is now a managed {} database.", compose.name, engine.label()),
    )?;

    Ok(Redirect::back())
}

/// The Compose name, unless the project already uses it for another database.
async fn adopted_name(service: &Service, compose_name: &str) -> laravel::Result<String> {
    let taken = Database::query()
        .filter(Database::project_id.eq(service.project_id))
        .filter(Database::name.eq(compose_name))
        .exists()
        .await?;

    Ok(if taken {
        format!("{}-{compose_name}", service.app_name)
    } else {
        compose_name.to_owned()
    })
}
