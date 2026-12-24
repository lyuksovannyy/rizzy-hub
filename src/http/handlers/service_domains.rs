use hub_ops::proxy::{Protocol, Scope};
use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::config::hub::Hub;
use crate::models::{Proxy, Service, ServiceDomain};
use crate::support::authentik;
use crate::support::dns;
use crate::support::proxies::{self, Attachment, Target};

#[laravel::input]
#[validate(authenticated)]
pub struct NewDomain {
    /// Not needed for WireGuard-only domains, which use the service's internal name. Its
    /// suffix decides the reach otherwise: .lan and .home stay on the LAN.
    #[validate(max_length(253))]
    pub hostname: Option<String>,
    #[validate(required, one_of("http", "tcp", "udp"))]
    pub protocol: String,
    #[serde(default)]
    pub wireguard_only: bool,
    /// The port the service publishes on its server.
    #[validate(required, min_value(1), max_value(65535))]
    pub port: i64,
    /// Raw services only; defaults to `port`.
    #[validate(min_value(1), max_value(65535))]
    pub public_port: Option<i64>,
    #[validate(required, max_length(36))]
    pub proxy: String,
    #[validate(max_length(32), regex("^[a-z0-9][a-z0-9-]*$"))]
    pub srv_service: Option<String>,
    #[serde(default)]
    pub proxied: bool,
}

/// Attaches a domain: the proxy routes it to the service over WireGuard. Public names get DNS
/// records when a connected zone holds them; LAN and WireGuard-only names are answered by the
/// proxies' own DNS servers.
pub async fn store(hub: Section<Hub>, service: Service, Valid(form): Valid<NewDomain>) -> laravel::Result<Redirect> {
    let Some(proxy) = Proxy::by_uuid(&form.proxy).await? else {
        invalid!(proxy => "Pick a proxy.");
    };
    let hostname = if form.wireguard_only {
        ""
    } else {
        form.hostname.as_deref().unwrap_or_default()
    };
    let scope = if form.wireguard_only {
        Scope::Internal
    } else if hostname.trim().is_empty() {
        invalid!(hostname => "Enter a hostname.");
    } else {
        proxies::scope_for(hostname.trim())
    };
    let route = Attachment {
        hostname,
        protocol: Protocol::parse(&form.protocol).unwrap_or(Protocol::Http),
        scope,
        port: form.port,
        public_port: form.public_port,
        srv_service: form.srv_service.as_deref(),
        proxied: form.proxied,
        managed: false,
    };
    let (report, failed) = proxies::attach(&hub, Target::Service(&service), proxy, route).await?;
    inertia::flash(if failed { "error" } else { "toast" }, report)?;

    Ok(Redirect::back())
}

pub async fn destroy(hub: Section<Hub>, service_domain: ServiceDomain) -> laravel::Result<Redirect> {
    if service_domain.managed {
        inertia::flash(
            "error",
            format!(
                "{} is the service's own WireGuard name and goes only with the service.",
                service_domain.hostname
            ),
        )?;
        return Ok(Redirect::back());
    }
    if let Err(error) = dns::release_all(&service_domain.dns_owner()).await {
        inertia::flash(
            "error",
            format!("Couldn't remove its DNS records, so the domain stays: {error}"),
        )?;
        return Ok(Redirect::back());
    }

    let proxy_id = service_domain.proxy_id;
    let removed = service_domain.clone();
    service_domain.delete().await?;
    authentik::forget_guards_later(&hub, vec![removed])?;

    match proxies::sync_affected(&hub, proxy_id).await? {
        Ok(_) => inertia::flash("toast", "Domain removed.")?,
        Err(error) => inertia::flash("error", format!("Domain removed, but the proxy didn't update: {error}"))?,
    }

    Ok(Redirect::back())
}
