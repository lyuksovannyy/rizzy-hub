use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;
use laravel::task;

use crate::config::hub::Hub;
use crate::support::image_updates;

/// Asks about every container on every machine that wants newer images. Installs nothing.
pub async fn store(hub: Section<Hub>) -> laravel::Result<Redirect> {
    if image_updates::is_checking().await {
        inertia::flash("error", "The hub is asking already.")?;
        return Ok(Redirect::back());
    }
    let hub = Hub::clone(&hub);
    task::background(async move { image_updates::check_all(&hub).await.map(drop) })?;

    Ok(Redirect::back())
}
