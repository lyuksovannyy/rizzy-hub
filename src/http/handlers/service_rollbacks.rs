use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::{Deployment, Service};
use crate::support::deploys;
use crate::support::rollbacks::{self, Preview};

/// What returning to this deployment would bring back, and whether its images are still there.
/// Asks the server, so it can take a while.
pub async fn show(hub: Section<Hub>, deployment: Deployment) -> laravel::Result<Json<Preview>> {
    let service = Service::find_or_fail(deployment.service_id).await?;

    Ok(Json(rollbacks::preview(&hub, &service, &deployment).await?))
}

/// Returns the service to this deployment.
pub async fn store(hub: Section<Hub>, deployment: Deployment) -> laravel::Result<Redirect> {
    let service = Service::find_or_fail(deployment.service_id).await?;

    if let Some(reason) = rollbacks::refusal(&hub, &service, &deployment).await? {
        inertia::flash("error", format!("Not rolled back. {reason}"))?;
    } else if deploys::start_rollback(&service, &deployment, Hub::clone(&hub))
        .await?
        .is_none()
    {
        inertia::flash("error", deploys::busy_message(&service).await?)?;
    } else {
        inertia::flash("toast", format!("Rolling {} back…", service.name))?;
    }

    Ok(Redirect::back())
}
