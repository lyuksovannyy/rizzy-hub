use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::config::hub::Hub;
use crate::models::{Backup, Server, Service};
use crate::support::backup_compare::{self, Level};
use crate::support::{backups, deploys, restores};

#[laravel::input]
#[validate(authenticated)]
pub struct Restore {
    /// `local`, or a server's UUID.
    #[validate(required, max_length(36))]
    pub server: String,
    /// The worst difference between the backup and the service that was agreed to.
    #[validate(one_of("none", "slight", "major"))]
    pub accepts: Option<String>,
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
    let accepts = form.accepts.as_deref().and_then(Level::parse).unwrap_or(Level::None);
    match backup_compare::with_service(&backup, &service).await? {
        Ok(comparison) if comparison.level > accepts => invalid!(accepts => comparison.reasons()),
        Ok(_) => {}
        Err(error) => invalid!(accepts => error),
    }
    match restores::restore_if_free(&backup, server.as_ref(), accepts, Hub::clone(&hub)).await? {
        Some(_) => inertia::flash("toast", "Restoring…")?,
        None if backups::is_going(&backup).await? => inertia::flash("error", "This backup is being deleted.")?,
        None => inertia::flash("error", deploys::busy_message(&service).await?)?,
    }

    Ok(Redirect::back())
}
