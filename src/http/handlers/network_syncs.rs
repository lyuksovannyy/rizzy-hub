use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::support::network;

/// Re-applies every server's WireGuard config, for after the gateway or its endpoint changes.
pub async fn store(hub: Section<Hub>) -> laravel::Result<Redirect> {
    match network::sync(&hub).await {
        Ok(report) => inertia::flash("toast", report.join("\n"))?,
        Err(error) => inertia::flash("error", error.to_string())?,
    }

    Ok(Redirect::back())
}
