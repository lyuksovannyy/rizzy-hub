use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::Server;
use crate::support::agents;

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
