use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::config::hub::Hub;
use crate::models::{Backup, Server, Service};
use crate::support::{backups, deploys, restores, rollout_recovery};

#[laravel::input]
#[validate(authenticated)]
pub struct Restore {
    /// `local`, or a server's UUID.
    #[validate(required, max_length(36))]
    pub server: String,
}

/// Replaces the service's volumes with the backup's and deploys it on the chosen machine.
pub async fn store(hub: Section<Hub>, backup: Backup, Valid(form): Valid<Restore>) -> laravel::Result<Redirect> {
    let service = Service::find_or_fail(backup.service_id).await?;
    let server = match form.server.as_str() {
        "local" => None,
        value => {
            let Some(server) = Server::by_uuid(value).await? else {
                invalid!(server => "Pick a server.");
            };
            Some(server).filter(|server| !server.local)
        }
    };

    if backup.status != "succeeded" {
        inertia::flash("error", "Only a finished backup can be restored.")?;
        return Ok(Redirect::back());
    }
    if server.as_ref().map(|server| server.id) != service.server_id {
        rollout_recovery::abandon(&service, "Given up: the service was restored on another machine.").await?;
    }
    if backups::busy(&service).await? {
        inertia::flash("error", deploys::busy_message(&service).await?)?;
    } else {
        restores::restore(&backup, server.as_ref(), Hub::clone(&hub)).await?;
        inertia::flash("toast", "Restoring…")?;
    }

    Ok(Redirect::back())
}
