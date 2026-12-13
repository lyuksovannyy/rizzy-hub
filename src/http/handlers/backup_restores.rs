use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::config::hub::Hub;
use crate::models::{Backup, Server, Service};
use crate::support::backups;

#[laravel::input]
#[validate(authenticated)]
pub struct Restore {
    /// `local`, or a server's ID.
    #[validate(required, max_length(20))]
    pub server: String,
}

/// Replaces the service's volumes with the backup's and deploys it on the chosen machine.
pub async fn store(hub: Section<Hub>, backup: Backup, Valid(form): Valid<Restore>) -> laravel::Result<Redirect> {
    let service = Service::find_or_fail(backup.service_id).await?;
    let server = match form.server.as_str() {
        "local" => None,
        id => {
            let Ok(id) = id.parse::<u64>() else {
                invalid!(server => "Pick a server.");
            };
            Some(Server::find_or_fail(id).await?).filter(|server| !server.local)
        }
    };

    if backup.status != "succeeded" {
        inertia::flash("error", "Only a finished backup can be restored.")?;
    } else if backups::busy(&service).await? {
        inertia::flash("error", "Wait for the running operation to finish.")?;
    } else {
        backups::restore(&backup, server.as_ref(), Hub::clone(&hub)).await?;
        inertia::flash("toast", "Restoring…")?;
    }

    Ok(Redirect::back())
}
