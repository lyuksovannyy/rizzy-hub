use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::Service;
use crate::support::{deploys, image_updates};

/// Asks the registries about the service's images. Installs nothing.
pub async fn store(hub: Section<Hub>, service: Service) -> laravel::Result<Redirect> {
    if deploys::unfinished(&service).await? {
        inertia::flash("error", deploys::busy_message(&service).await?)?;
        return Ok(Redirect::back());
    }
    if !image_updates::check_now(&hub, &service).await? {
        inertia::flash(
            "error",
            "Automatic updates are off for every service of its Compose file, so there is nothing to look for.",
        )?;
        return Ok(Redirect::back());
    }
    let standings = image_updates::standings(&service).await?;
    let count = |state: &str| standings.values().filter(|standing| standing.state == state).count();
    let message = match (count("available"), count("unknown")) {
        (0, 0) => "Up to date.".to_owned(),
        (0, unknown) => format!("No newer image found. {unknown} could not be checked."),
        (1, _) => "A newer image is out for 1 container.".to_owned(),
        (available, _) => format!("Newer images are out for {available} containers."),
    };
    inertia::flash("toast", message)?;

    Ok(Redirect::back())
}
