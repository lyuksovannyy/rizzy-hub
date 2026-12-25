use hub_ops::OpsError;
use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::{Proxy, Server};
use crate::support::proxies;

/// Forgets a proxy whose server is gone for good, without stopping it there. What the hub kept
/// about its guarded domains goes as well, so nothing may still run on that server: it would
/// go on asking at an address that anything can have from now on.
pub async fn destroy(hub: Section<Hub>, proxy: Proxy) -> laravel::Result<Redirect> {
    let server = Server::find_or_fail(proxy.server_id).await?;
    if let Some(refusal) = why_kept(&hub, &proxy, &server).await? {
        inertia::flash("error", refusal)?;
        return Ok(Redirect::back());
    }

    proxies::forget(&hub, proxy).await?;
    inertia::flash("toast", format!("The proxy on {} is forgotten.", server.name))?;

    Ok(Redirect::back())
}

async fn why_kept(hub: &Hub, proxy: &Proxy, server: &Server) -> laravel::Result<Option<String>> {
    if server.local {
        return Ok(Some(
            "This proxy runs on the hub's own machine, which isn't gone. Remove it instead.".into(),
        ));
    }
    if proxies::is_in_use(proxy).await? {
        return Ok(Some("Domains still use this proxy. Remove them first.".into()));
    }

    Ok(match server.ssh(hub).run_script("true").await {
        Ok(_) => Some(format!(
            "{} answers, so its proxy can be stopped. Remove it instead.",
            server.name
        )),
        Err(OpsError::Failed { .. } | OpsError::TimedOut { .. }) => None,
        Err(error) => Some(format!("Couldn't ask {} whether it is gone: {error}", server.name)),
    })
}
