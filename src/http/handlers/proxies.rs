use hub_ops::wireguard::{self, Install};
use laravel::config::Section;
use laravel::inertia;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::invalid;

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

#[laravel::input]
#[validate(authenticated)]
pub struct ProxySettings {
    /// Its private address on the home network, such as 192.168.1.5.
    #[validate(max_length(45))]
    pub lan_address: Option<String>,
    #[serde(default)]
    pub dns: bool,
    #[validate(max_length(255))]
    pub dns_upstream: Option<String>,
}

/// Sets where LAN names are served and whether CoreDNS runs next to Traefik. Binding port 53
/// needs a newer root helper, which is reinstalled first when needed.
pub async fn update(
    hub: Section<Hub>,
    mut proxy: Proxy,
    Valid(form): Valid<ProxySettings>,
) -> laravel::Result<Redirect> {
    let lan_address = form.lan_address.as_deref().map(str::trim).filter(|a| !a.is_empty());
    if let Some(address) = lan_address
        && !address.parse::<std::net::Ipv4Addr>().is_ok_and(|ip| ip.is_private())
    {
        invalid!(lan_address => "Use the server's private IPv4 address on your home network, such as 192.168.1.5.");
    }
    let upstream = form
        .dns_upstream
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .unwrap_or("1.1.1.1 1.0.0.1");
    if upstream
        .split_whitespace()
        .any(|a| a.parse::<std::net::IpAddr>().is_err())
    {
        invalid!(dns_upstream => "List resolver IP addresses separated by spaces, such as 1.1.1.1 9.9.9.9.");
    }
    if lan_address.is_none()
        && ServiceDomain::query()
            .filter(ServiceDomain::proxy_id.eq(proxy.id))
            .filter(ServiceDomain::scope.eq("lan"))
            .exists()
            .await?
    {
        invalid!(lan_address => "LAN domains use this address. Remove them first.");
    }

    let server = Server::find_or_fail(proxy.server_id).await?;
    if form.dns && !proxy.dns {
        let ssh = server.ssh(&hub);
        if !wireguard::helper_answers_dns(&ssh).await {
            match wireguard::install(&ssh).await {
                Ok(Install::Installed(_)) => {}
                Ok(Install::NeedsRoot { command, reason }) => {
                    inertia::flash(
                        "error",
                        format!(
                            "The DNS server needs root once to bind port 53. On the server, run:\n{command}\n\nThen turn it on again. ({reason})"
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
    }

    update!(proxy {
        lan_address: lan_address,
        dns: form.dns,
        dns_upstream: upstream,
    })
    .await?;

    match proxies::sync_affected(&hub, proxy.id).await? {
        Ok(output) => inertia::flash("toast", output)?,
        Err(error) => inertia::flash("error", format!("Saved, but the proxy didn't update: {error}"))?,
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
