use hub_ops::{Action, Podman};
use laravel::auth::Authenticated;
use laravel::config::Section;
use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::User;
use crate::support::agents;

/// Starts (or replaces) this account's T3 Code container.
pub async fn store(hub: Section<Hub>, Authenticated(mut user): Authenticated<User>) -> laravel::Result<Redirect> {
    let token = match &user.t3_token {
        Some(token) => token.clone(),
        None => {
            let token = laravel::str::random(48);
            update!(user { t3_token: &token }).await?;
            token
        }
    };

    let spec = agents::spec(&user, &token, &hub).map_err(laravel::Error::msg)?;

    match Podman::local().run_detached(&spec).await {
        Ok(_) => inertia::flash(
            "toast",
            "T3 Code is starting. The first start installs it and takes a minute.",
        )?,
        Err(error) => inertia::flash("error", error.to_string())?,
    }

    Ok(Redirect::back())
}

pub async fn destroy(Authenticated(user): Authenticated<User>) -> laravel::Result<Redirect> {
    if let Err(error) = Podman::local().act(&agents::container_name(&user), Action::Stop).await {
        inertia::flash("error", error.to_string())?;
    }

    Ok(Redirect::back())
}
