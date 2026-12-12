use hub_ops::wireguard::{self, Install};
use laravel::config::Section;
use laravel::inertia;
use laravel::model::create;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::{Proxy, Server, ServiceDomain};
use crate::support::proxies;

#[laravel::input]
#[validate(authenticated)]
pub struct NewProxy {
    /// Let's Encrypt no longer emails about expiry, so this is optional.
    #[validate(email, max_length(255))]
    pub acme_email: Option<String>,
}

/// Installs Traefik on the server. Binding 80 and 443 as the rootless user needs one root
/// change, which the WireGuard helper makes; older helpers are reinstalled first.
pub async fn store(hub: Section<Hub>, server: Server, Valid(form): Valid<NewProxy>) -> laravel::Result<Redirect> {
    if Proxy::query().filter(Proxy::server_id.eq(server.id)).exists().await? {
        inertia::flash("error", "This server already has a proxy.")?;
        return Ok(Redirect::back());
    }

    let ssh = server.ssh(&hub);
    if !wireguard::helper_opens_ports(&ssh).await {
        match wireguard::install(&ssh).await {
            Ok(Install::Installed(_)) => {}
            Ok(Install::NeedsRoot { command, reason }) => {
                inertia::flash(
                    "error",
                    format!(
                        "The proxy needs root once to open ports 80 and 443. On the server, run:\n{command}\n\nThen click Install proxy again. ({reason})"
                    ),
                )?;
                return Ok(Redirect::back());
            }
            Err(error) => {
                inertia::flash("error", error.to_string())?;
                return Ok(Redirect::back());
            }
        }
    }

    let mut proxy = create!(Proxy {
        server: &server,
        acme_email: form.acme_email.as_deref().map(str::trim).filter(|e| !e.is_empty()),
    })
    .await?;

    match proxies::sync(&hub, &mut proxy).await? {
        Ok(output) => inertia::flash("toast", output)?,
        Err(error) => inertia::flash("error", format!("Traefik didn't start: {error}"))?,
    }

    Ok(Redirect::back())
}

/// Stops Traefik and forgets it. Its certificates stay on the server.
pub async fn destroy(hub: Section<Hub>, proxy: Proxy) -> laravel::Result<Redirect> {
    if ServiceDomain::query()
        .filter(ServiceDomain::proxy_id.eq(proxy.id))
        .exists()
        .await?
    {
        inertia::flash("error", "Domains still use this proxy. Remove them first.")?;
        return Ok(Redirect::back());
    }

    let server = Server::find_or_fail(proxy.server_id).await?;
    if let Err(error) = hub_ops::proxy::Proxy::remove(&server.ssh(&hub)).await {
        inertia::flash("error", format!("Couldn't stop Traefik: {error}"))?;
        return Ok(Redirect::back());
    }
    proxy.delete().await?;
    inertia::flash("toast", "Proxy removed.")?;

    Ok(Redirect::back())
}
