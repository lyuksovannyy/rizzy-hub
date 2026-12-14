use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::support::agents;

/// Installs T3 Code on every server that lacks it; each one links to the main instance once
/// it starts.
pub async fn store(hub: Section<Hub>) -> laravel::Result<Redirect> {
    let report = agents::set_up(&hub).await?;
    inertia::flash("toast", report.join("\n"))?;

    Ok(Redirect::back())
}
