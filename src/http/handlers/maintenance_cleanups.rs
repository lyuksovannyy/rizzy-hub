use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;
use laravel::task;

use crate::config::hub::Hub;
use crate::support::cleanups;

/// Cleans up now, whatever the hour and also when the nightly one is off.
pub async fn store(hub: Section<Hub>) -> laravel::Result<Redirect> {
    if cleanups::is_running().await {
        inertia::flash("error", "A cleanup is running already.")?;
        return Ok(Redirect::back());
    }
    let hub = Hub::clone(&hub);
    task::background(async move { cleanups::run(&hub).await.map(drop) })?;

    Ok(Redirect::back())
}
