use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::Service;
use crate::support::backups;

/// Backs the service up now, whatever its schedule says.
pub async fn store(hub: Section<Hub>, service: Service) -> laravel::Result<Redirect> {
    if !backups::has_destinations().await? {
        inertia::flash("error", "Add an S3 destination before backing up.")?;
    } else if service
        .stack()
        .map(|s| s.backed_up_volumes().is_empty())
        .unwrap_or(true)
    {
        inertia::flash(
            "error",
            "This service declares no named volumes, so there is nothing to back up.",
        )?;
    } else if backups::busy(&service).await? {
        inertia::flash("error", "Wait for the running operation to finish.")?;
    } else {
        backups::start(&service, "manual", Hub::clone(&hub)).await?;
        inertia::flash("toast", "Backing up…")?;
    }

    Ok(Redirect::back())
}
