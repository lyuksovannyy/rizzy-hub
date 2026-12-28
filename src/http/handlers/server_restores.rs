use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::Server;
use crate::support::restores::{self, ServerRestore};

/// Restores the newest backup of every service and database on this server, after its machine was replaced.
pub async fn store(hub: Section<Hub>, server: Server) -> laravel::Result<Redirect> {
    let ServerRestore { started, left_out } = restores::restore_server(&server, &hub).await?;
    let restoring = format!("Restoring {started} service(s) and database(s)…");

    if !left_out.is_empty() {
        let left_out = left_out.join(", ");
        let reason = format!(
            "The newest backup of {left_out} doesn't fit, so restore it on the service's own Backups tab, which says why."
        );
        let message = if started == 0 {
            reason
        } else {
            format!("{restoring} {reason}")
        };
        inertia::flash("error", message)?;
    } else if started == 0 {
        inertia::flash("error", "Nothing on this server has a backup to restore.")?;
    } else {
        inertia::flash("toast", restoring)?;
    }

    Ok(Redirect::back())
}
