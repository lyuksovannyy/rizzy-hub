use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::{Database, DatabaseBackup};
use crate::support::database_backups;

/// Replaces everything in the database with the backup's dump.
pub async fn store(hub: Section<Hub>, backup: DatabaseBackup) -> laravel::Result<Redirect> {
    let mut database = Database::find_or_fail(backup.database_id).await?;

    if backup.status != "succeeded" {
        inertia::flash("error", "Only a finished backup can be restored.")?;
    } else if database_backups::busy(&database).await?
        || !database_backups::restore(&mut database, &backup, Hub::clone(&hub)).await?
    {
        inertia::flash("error", "Wait for the running operation to finish.")?;
    } else {
        inertia::flash("toast", "Restoring…")?;
    }

    Ok(Redirect::back())
}
