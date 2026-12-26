use laravel::inertia;
use laravel::prelude::*;

use crate::models::{Deployment, Service};
use crate::support::{deploys, rollbacks};

/// Gives the service back the Compose file and variables of this deployment, for the next deploy.
/// The way back to what a rollback replaced.
pub async fn store(deployment: Deployment) -> laravel::Result<Redirect> {
    let mut service = Service::find_or_fail(deployment.service_id).await?;

    if deploys::busy(&service).await? {
        inertia::flash("error", deploys::busy_message(&service).await?)?;
        return Ok(Redirect::back());
    }
    match rollbacks::load_settings(&mut service, &deployment).await? {
        Ok(()) if service.source().is_some() => inertia::flash(
            "toast",
            "Variables brought back. They take effect with the next deploy, which fetches the Compose file from Git.",
        )?,
        Ok(()) => inertia::flash(
            "toast",
            "Compose file and variables brought back. They take effect with the next deploy.",
        )?,
        Err(reason) => inertia::flash("error", format!("Not brought back. {reason}"))?,
    }

    Ok(Redirect::back())
}
