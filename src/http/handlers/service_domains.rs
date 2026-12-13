use hub_ops::proxy::{self as ops, Protocol};
use laravel::config::Section;
use laravel::inertia;
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::config::hub::Hub;
use crate::models::{Proxy, Server, Service, ServiceDomain};
use crate::support::{dns, proxies};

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
    if proxies::upstream(&service).await?.is_none() {
        invalid!(hostname => "Domains need the service on a machine in the WireGuard network. For this machine, use Add this machine on the Servers page and connect it.");
    }
    let hostname = form.hostname.trim().trim_end_matches('.').to_ascii_lowercase();
    if !ops::is_valid_hostname(&hostname) {
        invalid!(hostname => "Use a full hostname such as web.example.com.");
    }
    let Some(mut proxy) = Proxy::find(form.proxy).await? else {
        invalid!(proxy => "Pick a proxy.");
    };
    let protocol = Protocol::parse(&form.protocol).unwrap_or(Protocol::Http);
    let public_port = match protocol {
        Protocol::Http => 443,
        _ => form.public_port.unwrap_or(form.port),
    };

    let taken = ServiceDomain::query().filter(ServiceDomain::proxy_id.eq(proxy.id));
    if protocol == Protocol::Http {
        if taken
            .filter(ServiceDomain::protocol.eq("http"))
            .filter(ServiceDomain::hostname.eq(hostname.as_str()))
            .exists()
            .await?
        {
            invalid!(hostname => "This proxy already serves that hostname.");
        }
    } else {
        if public_port < 80 || ops::RESERVED_PORTS.iter().any(|p| i64::from(*p) == public_port) {
            invalid!(public_port => "Pick a port of 80 or above other than 80, 443, 22 and 51820.");
        }
        if taken
            .filter(ServiceDomain::protocol.eq(protocol.slug()))
            .filter(ServiceDomain::public_port.eq(public_port))
            .exists()
            .await?
        {
            invalid!(public_port => "This proxy already uses that port.");
        }
    }

    let domain = create!(ServiceDomain {
        service: &service,
        proxy: &proxy,
        hostname: &hostname,
        protocol: protocol.slug(),
        port: form.port,
        public_port,
        srv_service: form
            .srv_service
            .as_deref()
            .filter(|s| !s.is_empty() && protocol != Protocol::Http),
        proxied: form.proxied && protocol == Protocol::Http,
    })
    .await?;

    let proxy_server = Server::find_or_fail(proxy.server_id).await?;
    let mut report = Vec::new();
    let mut failed = false;
    match proxies::publish_dns(&domain, &proxy_server).await? {
        Ok(Some(records)) => report.push(format!("DNS: created {records}.")),
        Ok(None) => report.push(format!(
            "No connected DNS zone holds {hostname}; point it at {} yourself.",
            proxies::public_address(&proxy_server).unwrap_or_else(|| proxy_server.host.clone())
        )),
        Err(error) => {
            failed = true;
            report.push(format!("DNS: {error}"));
        }
    }
    match proxies::sync(&hub, &mut proxy).await? {
        Ok(_) => report.push(format!("{} now routes {hostname}.", proxy_server.name)),
        Err(error) => {
            failed = true;
            report.push(format!("Proxy: {error}"));
        }
    }
    if protocol != Protocol::Http {
        report.push(format!(
            "Open {} port {public_port} in {}'s cloud firewall if it has one.",
            protocol.slug().to_uppercase(),
            proxy_server.name
        ));
    }

    inertia::flash(if failed { "error" } else { "toast" }, report.join("\n"))?;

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
