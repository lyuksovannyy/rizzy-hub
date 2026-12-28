use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::Proxy;
use crate::support::proxies;

/// Pushes the proxy's config again, e.g. after its server was down or replaced. The DNS servers follow:
/// they pass people on only to ports that it said it has.
pub async fn store(hub: Section<Hub>, proxy: Proxy) -> laravel::Result<Redirect> {
    match proxies::sync_affected(&hub, proxy.id).await? {
        Ok(synced) if synced.missed.is_empty() => inertia::flash("toast", synced.output)?,
        Ok(synced) => inertia::flash("error", format!("Pushed. {}", synced.missed.join("\n")))?,
        Err(error) => inertia::flash("error", error)?,
    }

    Ok(Redirect::back())
}
