use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::Database;
use crate::support::{backups, database_backups};

/// Dumps the managed database to every S3 destination now, whatever its schedule says.
pub async fn store(hub: Section<Hub>, database: Database) -> laravel::Result<Redirect> {
    if !database.is_managed() {
        inertia::flash("error", "This database is backed up with its service.")?;
    } else if !backups::has_destinations().await? {
        inertia::flash("error", "Add an S3 destination before backing up.")?;
    } else if database_backups::start(&database, "manual", Hub::clone(&hub))
        .await?
        .is_some()
    {
        inertia::flash("toast", "Backing up…")?;
    } else {
        inertia::flash("error", "Wait for the running operation to finish.")?;
    }

    Ok(Redirect::back())
}
