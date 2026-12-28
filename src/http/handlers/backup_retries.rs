use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::Backup;
use crate::support::backup_uploads;

/// Stores an uploaded backup that no storage took, from the file the hub kept of it.
pub async fn store(hub: Section<Hub>, backup: Backup) -> laravel::Result<Redirect> {
    match backup_uploads::store_again(&hub, backup).await? {
        Ok(()) => inertia::flash("toast", "Copying it to the storage…")?,
        Err(reason) => inertia::flash("error", reason)?,
    }

    Ok(Redirect::back())
}
