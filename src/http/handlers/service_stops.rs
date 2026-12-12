use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::Service;
use crate::support::deploys::{self, Action};

/// Stops the service's containers and keeps them, so a deploy brings them back.
pub async fn store(hub: Section<Hub>, service: Service) -> laravel::Result<Redirect> {
    if deploys::busy(&service).await? {
        inertia::flash("error", "Wait for the running operation to finish.")?;
    } else {
        deploys::start(&service, Action::Stop, Hub::clone(&hub)).await?;
    }

    Ok(Redirect::back())
}
