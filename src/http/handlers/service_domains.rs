use hub_ops::proxy::Protocol;
use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::config::hub::Hub;
use crate::models::{Proxy, Service, ServiceDomain};
use crate::support::dns;
use crate::support::proxies::{self, Attachment};

#[laravel::input]
#[validate(authenticated)]
pub struct NewDomain {
    #[validate(required, max_length(253))]
    pub hostname: String,
    #[validate(required, one_of("http", "tcp", "udp"))]
    pub protocol: String,
    /// The port the service publishes on its server.
    #[validate(required, min_value(1), max_value(65535))]
    pub port: i64,
    /// Raw services only; defaults to `port`.
    #[validate(min_value(1), max_value(65535))]
    pub public_port: Option<i64>,
    #[validate(required)]
    pub proxy: u64,
    #[validate(max_length(32), regex("^[a-z0-9][a-z0-9-]*$"))]
    pub srv_service: Option<String>,
    #[serde(default)]
    pub proxied: bool,
}

/// Attaches a domain: the proxy routes it to the service over WireGuard, and when a connected
/// DNS zone holds the hostname, the hub creates its records.
pub async fn store(hub: Section<Hub>, service: Service, Valid(form): Valid<NewDomain>) -> laravel::Result<Redirect> {
    let Some(proxy) = Proxy::find(form.proxy).await? else {
        invalid!(proxy => "Pick a proxy.");
    };
    let route = Attachment {
        hostname: &form.hostname,
        protocol: Protocol::parse(&form.protocol).unwrap_or(Protocol::Http),
        port: form.port,
        public_port: form.public_port,
        srv_service: form.srv_service.as_deref(),
        proxied: form.proxied,
    };
    let (report, failed) = proxies::attach(&hub, &service, proxy, route).await?;
    inertia::flash(if failed { "error" } else { "toast" }, report)?;

    Ok(Redirect::back())
}

pub async fn destroy(hub: Section<Hub>, service_domain: ServiceDomain) -> laravel::Result<Redirect> {
    if let Err(error) = dns::release_all(&service_domain.dns_owner()).await {
        inertia::flash(
            "error",
            format!("Couldn't remove its DNS records, so the domain stays: {error}"),
        )?;
        return Ok(Redirect::back());
    }

    let mut proxy = Proxy::find_or_fail(service_domain.proxy_id).await?;
    service_domain.delete().await?;

    match proxies::sync(&hub, &mut proxy).await? {
        Ok(_) => inertia::flash("toast", "Domain removed.")?,
        Err(error) => inertia::flash("error", format!("Domain removed, but the proxy didn't update: {error}"))?,
    }

    Ok(Redirect::back())
}
