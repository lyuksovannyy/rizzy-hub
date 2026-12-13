use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::Server;
use crate::support::backups;

/// Restores the newest backup of every service on this server, after its machine was replaced.
pub async fn store(hub: Section<Hub>, server: Server) -> laravel::Result<Redirect> {
    let started = backups::restore_server(&server, &hub).await?;

    if started == 0 {
        inertia::flash("error", "No service on this server has a backup to restore.")?;
    } else {
        inertia::flash("toast", format!("Restoring {started} service(s)…"))?;
    }

    Ok(Redirect::back())
}
