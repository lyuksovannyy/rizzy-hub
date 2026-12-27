use hub_ops::Engine;
use laravel::db::Json;
use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::models::Service;
use crate::support::databases;

#[laravel::input]
#[validate(authenticated)]
pub struct Adoption {
    /// The Compose service that runs the database.
    #[validate(required, max_length(128))]
    pub name: String,
}

/// Manages a database the Compose file runs again after the user stopped managing it, so
/// backups dump it. The file is never changed.
pub async fn store(mut service: Service, Valid(form): Valid<Adoption>) -> laravel::Result<Redirect> {
    let Ok(stack) = service.stack() else {
        invalid!(name => "Fix the Compose file first.");
    };
    let Some(compose) = stack.services.iter().find(|s| s.name == form.name) else {
        invalid!(name => "The Compose file has no such service.");
    };
    let Some(engine) = Engine::detect(&compose.image) else {
        invalid!(name => "That service doesn't run a database the hub recognises.");
    };

    let unmanaged: Vec<String> = service
        .unmanaged_databases
        .iter()
        .filter(|name| **name != form.name)
        .cloned()
        .collect();
    update!(service {
        unmanaged_databases: Json(unmanaged)
    })
    .await?;
    if databases::adopt(&service, &stack, &form.name).await?.is_some() {
        databases::follow_running(&service).await?;
        inertia::flash(
            "toast",
            format!("{} is now a managed {} database.", form.name, engine.label()),
        )?;
    }

    Ok(Redirect::back())
}
