use hub_ops::wireguard::{self, Install};
use laravel::config::Section;
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::json;

use crate::config::hub::Hub;
use crate::models::{Proxy, Server, Service, ServiceDomain};
use crate::support::proxies;

/// Every proxy with the hostnames it routes, and the machines that could run one.
pub async fn index() -> laravel::Result<Page> {
    let mut proxies = Vec::new();
    let mut taken = Vec::new();
    for proxy in Proxy::query().order_by(Proxy::id.asc()).get().await? {
        let server = Server::find_or_fail(proxy.server_id).await?;
        taken.push(server.id);
        let mut routes = Vec::new();
        for domain in ServiceDomain::query()
            .filter(ServiceDomain::proxy_id.eq(proxy.id))
            .order_by(ServiceDomain::hostname.asc())
            .get()
            .await?
        {
            let service = match domain.service_id {
                Some(id) => Service::find(id).await?,
                None => None,
            };
            routes.push(json!({
                "domain": domain,
                "service": service.map(|s| json!({ "uuid": s.uuid, "name": s.name })),
            }));
        }
        proxies.push(json!({
            "proxy": proxy,
            "server": { "uuid": server.uuid, "name": server.name, "wg_address": server.wg_address },
            "publicAddress": proxies::public_address(&server),
            "routes": routes,
        }));
    }
    let machines: Vec<_> = Server::query()
        .order_by(Server::name.asc())
        .get()
        .await?
        .into_iter()
        .filter(|server| server.wg_address.is_some() && !taken.contains(&server.id))
        .map(|server| json!({ "uuid": server.uuid, "name": server.name, "host": server.host }))
        .collect();

    Ok(inertia::render("Proxies/Index", props! { proxies, machines }))
}

#[laravel::input]
#[validate(authenticated)]
pub struct NewProxy {
    /// The machine that will take the traffic: one with open ports, such as a VPS.
    #[validate(required, max_length(36))]
    pub server: String,
    /// Let's Encrypt no longer emails about expiry, so this is optional.
    #[validate(email, max_length(255))]
    pub acme_email: Option<String>,
}

/// Installs Traefik on the server. Binding 80 and 443 as the rootless user needs one root
/// change, which the WireGuard helper makes; older helpers are reinstalled first.
pub async fn store(hub: Section<Hub>, Valid(form): Valid<NewProxy>) -> laravel::Result<Redirect> {
    let Some(server) = Server::by_uuid(&form.server).await? else {
        invalid!(server => "Pick a machine.");
    };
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
}

/// Sets the address LAN names are served on.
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
    if lan_address.is_none()
        && ServiceDomain::query()
            .filter(ServiceDomain::proxy_id.eq(proxy.id))
            .filter(ServiceDomain::scope.eq("lan"))
            .exists()
            .await?
    {
        invalid!(lan_address => "LAN domains use this address. Remove them first.");
    }

    update!(proxy {
        lan_address: lan_address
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
        .filter(ServiceDomain::managed.eq(false))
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
    // The services' own .internal names move to another proxy on their next deploy.
    let proxy_id = proxy.id;
    for domain in ServiceDomain::query()
        .filter(ServiceDomain::proxy_id.eq(proxy_id))
        .get()
        .await?
    {
        domain.delete().await?;
    }
    proxy.delete().await?;
    let _ = proxies::sync_affected(&hub, proxy_id).await?;
    inertia::flash("toast", "Proxy removed.")?;

    Ok(Redirect::back())
}
