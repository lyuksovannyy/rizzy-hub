use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::Service;
use crate::support::deploys::{self, Action};

/// Stops the service's containers and keeps them, so a deploy brings them back.
pub async fn store(hub: Section<Hub>, service: Service) -> laravel::Result<Redirect> {
    if deploys::start_if_free(&service, Action::Stop, Hub::clone(&hub))
        .await?
        .is_none()
    {
        inertia::flash("error", deploys::busy_message(&service).await?)?;
    }

    Ok(Redirect::back())
}
