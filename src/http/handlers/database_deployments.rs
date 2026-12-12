use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::Database;
use crate::support::databases::{self, Action};

/// (Re)starts a managed database with its current image version. The data volume stays.
pub async fn store(hub: Section<Hub>, mut database: Database) -> laravel::Result<Redirect> {
    if !database.is_managed() {
        inertia::flash(
            "error",
            "This database is part of a service; deploy the service instead.",
        )?;
    } else if databases::is_busy(&database) {
        inertia::flash("error", "An operation is already running.")?;
    } else {
        databases::start(&mut database, Action::Deploy, Hub::clone(&hub)).await?;
    }

    Ok(Redirect::back())
}
