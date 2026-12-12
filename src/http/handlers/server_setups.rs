use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::http::handlers::server_checks;
use crate::models::Server;

/// Runs the fixed, unprivileged setup script, then checks the server again.
pub async fn store(hub: Section<Hub>, server: Server) -> laravel::Result<Redirect> {
    match hub_ops::setup::setup(&server.ssh(&hub)).await {
        Ok(output) => inertia::flash("toast", output.trim().to_owned())?,
        Err(error) => {
            inertia::flash("error", error.to_string())?;
            return Ok(Redirect::back());
        }
    }

    server_checks::store(hub, server).await
}
