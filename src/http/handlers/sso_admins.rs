use std::collections::BTreeMap;

use laravel::config::Section;
use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;
use laravel::task;
use laravel::validation::invalid;

use crate::config::hub::Hub;
use crate::models::Service;
use crate::support::{authentik, catalog};

#[laravel::input]
#[validate(authenticated)]
pub struct NewAdmin {
    #[validate(required, max_length(150))]
    pub name: String,
    #[validate(required, max_length(150))]
    pub username: String,
    #[transform(lowercase)]
    #[validate(required, email)]
    pub email: String,
    #[validate(required, min_length(8), max_length(200), confirmed)]
    pub password: String,
}

/// Gives an Authentik installed without one the admin account the SSO page asks for, so
/// someone can sign in besides its recovery account. Authentik may take a while to answer, so
/// the account is made in the background; failing that, Authentik's next deploy makes it.
pub async fn store(hub: Section<Hub>, service: Service, Valid(form): Valid<NewAdmin>) -> laravel::Result<Redirect> {
    if !authentik::is_authentik(&service) {
        laravel::abort!(404);
    }
    if service.variables().contains_key(authentik::FIRST_ADMIN[0]) {
        invalid!(username => "This Authentik already has its admin from the hub.");
    }
    let admin = super::sso::admin_variables(&form.username, &form.name, &form.email, &form.password)?;

    let env = catalog::with_variables(
        service.env.as_deref().map(String::as_str).unwrap_or_default(),
        &BTreeMap::from(admin),
    );
    let mut service = service;
    update!(service { env: Some(env) }).await?;

    let username = form.username.trim().to_owned();
    let hub = Hub::clone(&hub);
    task::background(async move {
        if let Some(Err(error)) = authentik::first_admin(&hub, &service).await? {
            tracing::warn!(%error, "couldn't create the Authentik admin; its next deploy will");
        }
        Ok(())
    })?;
    inertia::flash(
        "toast",
        format!(
            "Creating {username} in Authentik. Sign in with it in a minute; if Authentik is down, its next deploy does it."
        ),
    )?;

    Ok(Redirect::back())
}
