use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::http::handlers::sso;
use crate::models::{Service, SsoWiring};
use crate::support::{authentik_setup, sso_wiring};

#[laravel::input]
#[validate(authenticated)]
pub struct NewWiring {
    /// What to connect, as the page names it. Empty means everything that isn't connected and
    /// wasn't disconnected.
    #[validate(max_length(100))]
    pub target: Option<String>,
}

/// Connects one thing, or everything, to an Authentik whose setup is ready.
pub async fn store(hub: Section<Hub>, authentik: Service, Valid(form): Valid<NewWiring>) -> laravel::Result<Redirect> {
    let authentik = match authentik_setup::ready(&authentik).await? {
        Ok(ready) => ready,
        Err(reason) => {
            inertia::flash("error", reason)?;
            return Ok(redirect!(sso::show));
        }
    };
    let targets: Vec<String> = form.target.into_iter().filter(|target| !target.is_empty()).collect();

    match sso_wiring::start(&hub, &authentik, &targets).await? {
        Err(reason) => inertia::flash("error", reason)?,
        Ok(0) if targets.is_empty() => inertia::flash("toast", "Everything that can be is connected already.")?,
        Ok(0) => inertia::flash("error", "It is being connected already, or it is gone.")?,
        // The list says what happens from here on.
        Ok(_) => {}
    }

    Ok(redirect!(sso::show))
}

/// Takes the hub's own sign-in away. Apps and domains are disconnected where they are connected.
pub async fn destroy(hub: Section<Hub>, wiring: SsoWiring) -> laravel::Result<Redirect> {
    if wiring.target != sso_wiring::Subject::Panel.target() {
        laravel::abort!(404);
    }

    match sso_wiring::disconnect_panel(&hub, &wiring).await? {
        Ok(()) => inertia::flash(
            "toast",
            "The hub no longer signs in through Authentik. Passwords work as before.",
        )?,
        Err(reason) => inertia::flash("error", reason)?,
    }

    Ok(redirect!(sso::show))
}
