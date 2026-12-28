use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::Server;
use crate::support::restores;

/// Restores the newest backup of every service and database on this server, after its machine was replaced.
pub async fn store(hub: Section<Hub>, server: Server) -> laravel::Result<Redirect> {
    let started = restores::restore_server(&server, &hub).await?;

    if started == 0 {
        inertia::flash("error", "Nothing on this server has a backup to restore.")?;
    } else {
        inertia::flash("toast", format!("Restoring {started} service(s) and database(s)…"))?;
    }

    Ok(Redirect::back())
}
