use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::Service;
use crate::support::deploys::{self, Action};

/// Deploys the service as its Compose file stands now. Deploying again is a redeploy.
pub async fn store(hub: Section<Hub>, service: Service) -> laravel::Result<Redirect> {
    if service.is_blank() {
        inertia::flash("error", deploys::BLANK)?;
    } else if deploys::start_if_free(&service, Action::Deploy, Hub::clone(&hub))
        .await?
        .is_none()
    {
        inertia::flash("error", deploys::busy_message(&service).await?)?;
    } else {
        // Takes the place of "Deploy to apply it.", and is still true once the deploy has ended.
        inertia::flash("toast", "Deploy started.")?;
    }

    Ok(Redirect::back())
}
