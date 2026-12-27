use std::collections::HashSet;

use hub_ops::proxy::Scope;
use laravel::config::Section;
use laravel::inertia::{self, Page, props};
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::json;

use crate::config::hub::Hub;
use crate::http::handlers::operation_logs::reason;
use crate::models::{ManagedDnsRecord, Proxy, Server, ServiceDomain};
use crate::support::{looks, proxies, routing};

/// Every proxy with how many hosts it serves, and the machines that could run one.
pub async fn index() -> laravel::Result<Page> {
    let domains = ServiceDomain::query().get().await?;
    let kept: HashSet<String> = ManagedDnsRecord::query()
        .get()
        .await?
        .into_iter()
        .map(|record| record.owner)
        .collect();
    let mut proxies = Vec::new();
    let mut taken = Vec::new();
    for proxy in Proxy::query()
        .with(Proxy::server)
        .order_by(Proxy::id.asc())
        .get()
        .await?
    {
        let server = &proxy.server;
        taken.push(server.id);
        let rehoming = routing::rehoming(&proxy).await?;
        let hosts: Vec<_> = domains.iter().filter(|domain| domain.proxy_id == proxy.id).collect();
        proxies.push(json!({
            "uuid": proxy.uuid,
            "status": proxy.status,
            "status_detail": proxy.status_detail,
            "reason": (proxy.status == "failed").then(|| reason(proxy.status_detail.as_deref())).flatten(),
            "synced_at": proxy.synced_at,
            "acme_email": proxy.acme_email,
            "public_address": proxies::public_address(server),
            "lan_address": proxy.lan_address,
            "wg_address": server.wg_address,
            "dns": proxy.dns,
            "server": looks::machine(server),
            "hosts": hosts.len(),
            // What removing it does: where names go, whose DNS the person has to change, and
            // what holds it back.
            "moves": rehoming.moves.iter().map(|(domain, to)| json!({
                "hostname": domain.hostname,
                "to": to.server.name,
                "by_hand": domain.scope_kind() == Scope::Public && !kept.contains(&domain.dns_owner()),
            })).collect::<Vec<_>>(),
            "kept_by": rehoming.refusal(),
        }));
    }
    let machines: Vec<_> = Server::query()
        .order_by(Server::name.asc())
        .get()
        .await?
        .into_iter()
        .filter(|server| server.wg_address.is_some() && !taken.contains(&server.id))
        .map(|server| json!({ "uuid": server.uuid, "name": server.name, "host": server.host, "docker": server.podman_only("The proxy").is_some() }))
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

/// Installs Traefik on the chosen server.
pub async fn store(hub: Section<Hub>, Valid(form): Valid<NewProxy>) -> laravel::Result<Redirect> {
    let Some(server) = Server::by_uuid(&form.server).await? else {
        invalid!(server => "Pick a machine.");
    };
    if Proxy::query().filter(Proxy::server_id.eq(server.id)).exists().await? {
        invalid!(server => "This server already has a proxy.");
    }

    let acme_email = form.acme_email.as_deref().map(str::trim).filter(|e| !e.is_empty());
    match proxies::install(&hub, &server, acme_email).await? {
        Ok(output) => inertia::flash("toast", output)?,
        // It is there but didn't start: the list shows it, and installing again can't help.
        Err(error) if Proxy::query().filter(Proxy::server_id.eq(server.id)).exists().await? => {
            inertia::flash("error", error)?;
        }
        Err(error) => invalid!(install => error),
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
    if lan_address.is_some_and(|address| address.parse().is_ok_and(hub_ops::proxy::is_wireguard)) {
        invalid!(lan_address => "That is an address in the hub's WireGuard network, where devices at home can't reach it. Use the one your router gave the server.");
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

    // A DNS server passes names on once it is on a home network, and those that serve them have to
    // know it by then.
    let mut missed = match proxy.dns {
        true => proxies::sync_served_through(&hub, &proxy).await?,
        false => Vec::new(),
    };
    match proxies::sync_affected(&hub, proxy.id).await? {
        Ok(synced) => {
            missed.extend(synced.missed);
            if missed.is_empty() {
                inertia::flash("toast", synced.output)?;
            } else {
                inertia::flash("error", format!("Saved. {}", missed.join("\n")))?;
            }
        }
        Err(error) => inertia::flash("error", format!("Saved, but the proxy didn't update: {error}"))?,
    }

    Ok(Redirect::back())
}

/// Moves its services' names to other proxies, stops Traefik and forgets it. Its certificates stay
/// on the server.
pub async fn destroy(hub: Section<Hub>, mut proxy: Proxy) -> laravel::Result<Redirect> {
    let moved = match routing::rehome(&hub, &proxy).await? {
        Ok(moved) => moved,
        Err(refusal) => {
            inertia::flash("error", refusal)?;
            return Ok(Redirect::back());
        }
    };
    if !moved.is_empty() {
        // The DNS servers lead to the new places before this one stops.
        let _ = proxies::sync_affected(&hub, proxy.id).await?;
    }

    let server = Server::find_or_fail(proxy.server_id).await?;
    if let Err(error) = hub_ops::proxy::Proxy::remove(&server.ssh(&hub)).await {
        let error = format!("Couldn't stop Traefik: {error}");
        // The list offers to forget a proxy only once something about it failed.
        update!(proxy {
            status: "failed",
            status_detail: Some(error.clone()),
        })
        .await?;
        inertia::flash(
            "error",
            [
                moved,
                vec![
                    error,
                    "If that server is gone for good, choose Forget in the proxy's menu.".into(),
                ],
            ]
            .concat()
            .join("\n"),
        )?;
        return Ok(Redirect::back());
    }
    proxies::forget(&hub, proxy).await?;
    inertia::flash("toast", [vec!["Proxy removed.".to_owned()], moved].concat().join("\n"))?;

    Ok(Redirect::back())
}
