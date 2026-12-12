use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::Proxy;
use crate::support::proxies;

/// Pushes the proxy's config again, e.g. after its server was down or replaced.
pub async fn store(hub: Section<Hub>, mut proxy: Proxy) -> laravel::Result<Redirect> {
    match proxies::sync(&hub, &mut proxy).await? {
        Ok(output) => inertia::flash("toast", output)?,
        Err(error) => inertia::flash("error", error)?,
    }

    Ok(Redirect::back())
}
