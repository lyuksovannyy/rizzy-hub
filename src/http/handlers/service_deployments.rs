use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::Service;
use crate::support::deploys::{self, Action};

/// Deploys the service as its Compose file stands now. Deploying again is a redeploy.
pub async fn store(hub: Section<Hub>, service: Service) -> laravel::Result<Redirect> {
    if deploys::busy(&service).await? {
        inertia::flash("error", "A deploy is already running.")?;
    } else {
        deploys::start(&service, Action::Deploy, Hub::clone(&hub)).await?;
    }

    Ok(Redirect::back())
}
