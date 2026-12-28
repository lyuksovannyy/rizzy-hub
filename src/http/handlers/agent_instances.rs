use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::Server;
use crate::support::agents::{self, Removal};

#[laravel::input]
#[validate(authenticated)]
pub struct Uninstall {
    /// Also delete its volumes: sign-ins, sessions and the workspace.
    #[serde(default)]
    pub volumes: bool,
    /// Drop it from the hub without touching the server.
    #[serde(default)]
    pub forget: bool,
    /// Also delete its backups from every destination.
    #[serde(default)]
    pub backups: bool,
}

/// Installs T3 Code on a server. Once it answers, the main instance is linked to it.
pub async fn store(hub: Section<Hub>, server: Server) -> laravel::Result<Redirect> {
    match agents::install(&hub, &server).await? {
        Ok(_) => inertia::flash(
            "toast",
            format!(
                "Installing T3 Code on {}. The first start downloads it and takes a few minutes.",
                server.name
            ),
        )?,
        Err(reason) => inertia::flash("error", reason)?,
    }

    Ok(Redirect::back())
}

pub async fn destroy(hub: Section<Hub>, server: Server, Valid(form): Valid<Uninstall>) -> laravel::Result<Redirect> {
    let removal = match form.forget {
        true => Removal::Forget,
        false => Removal::Containers { volumes: form.volumes },
    };
    match agents::uninstall(&hub, &server, removal, form.backups).await? {
        Ok(()) if form.forget => {
            inertia::flash(
                "toast",
                format!("The hub no longer manages T3 Code on {}.", server.name),
            )?;
        }
        Ok(()) => inertia::flash("toast", format!("Uninstalling T3 Code from {}…", server.name))?,
        Err(reason) => inertia::flash("error", reason)?,
    }

    Ok(Redirect::back())
}
