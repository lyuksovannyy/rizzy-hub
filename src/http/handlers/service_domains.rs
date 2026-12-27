use hub_ops::proxy::{Protocol, Scope};
use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::config::hub::Hub;
use crate::http::handlers::proxy_routes::parse_target;
use crate::models::{Proxy, Service, ServiceDomain};
use crate::support::authentik;
use crate::support::proxies::{self, Attachment, Change, NameFor, Target};
use crate::support::{dns, routing};

#[laravel::input]
#[validate(authenticated)]
pub struct NewDomain {
    /// Its ending decides the reach: .lan and .home stay on the LAN, .internal in WireGuard.
    #[validate(max_length(253))]
    pub hostname: Option<String>,
    #[validate(required, one_of("http", "tcp", "udp"))]
    pub protocol: String,
    /// Only the old form sends this, for the .internal name the hub keeps for the service.
    #[serde(default)]
    pub wireguard_only: bool,
    /// The port the service publishes on its server.
    #[validate(required, min_value(1), max_value(65535))]
    pub port: i64,
    /// Raw services only; defaults to `port`.
    #[validate(min_value(1), max_value(65535))]
    pub public_port: Option<i64>,
    /// Only the old form names one: the hub finds the proxy itself.
    #[validate(max_length(36))]
    pub proxy: Option<String>,
    #[validate(max_length(32), regex("^[a-z0-9][a-z0-9-]*$"))]
    pub srv_service: Option<String>,
    #[serde(default)]
    pub proxied: bool,
}

/// Attaches a domain: a proxy routes it to the service over WireGuard. Public names get DNS
/// records; .lan, .home and .internal ones are answered by the proxies' own DNS servers.
pub async fn store(hub: Section<Hub>, service: Service, Valid(form): Valid<NewDomain>) -> laravel::Result<Redirect> {
    if proxies::upstream(&service).await?.is_none() {
        invalid!(hostname => proxies::OFF_THE_NETWORK);
    }
    let typed = if form.wireguard_only {
        proxies::internal_host(&service).await?
    } else {
        form.hostname.unwrap_or_default()
    };
    let hostname = proxies::check_new_name(&typed, NameFor::Service(&service)).await?;
    let scope = proxies::scope_for(&hostname);
    let proxy = match picked(form.proxy.as_deref()).await? {
        Some(proxy) => proxy,
        None => match routing::proxy_for(service.server_id, Some(&service), &hostname, scope).await? {
            Ok(proxy) => proxy,
            Err(problem) => invalid!(hostname => problem),
        },
    };
    let route = Attachment {
        hostname: &hostname,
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

/// The proxy a form names, if it names one.
async fn picked(uuid: Option<&str>) -> laravel::Result<Option<Proxy>> {
    let Some(uuid) = uuid else {
        return Ok(None);
    };
    match Proxy::by_uuid(uuid).await? {
        Some(proxy) => Ok(Some(proxy)),
        None => invalid!(proxy => "Pick a proxy."),
    }
}

#[laravel::input]
#[validate(authenticated)]
pub struct DomainEdit {
    /// Where an outside route is reached from. Without one the domain stays on its proxy.
    #[validate(max_length(36))]
    pub proxy: Option<String>,
    /// The port the service publishes on its server. An outside route has a `target` instead.
    #[validate(min_value(1), max_value(65535))]
    pub port: Option<i64>,
    #[validate(max_length(261))]
    pub target: Option<String>,
    #[serde(default)]
    pub target_https: bool,
    #[validate(min_value(1), max_value(65535))]
    pub public_port: Option<i64>,
    #[validate(max_length(32), regex("^[a-z0-9][a-z0-9-]*$"))]
    pub srv_service: Option<String>,
    #[serde(default)]
    pub proxied: bool,
}

/// Changes where a domain leads and which proxy serves it, without taking it down. Its name and
/// protocol stay.
pub async fn update(
    hub: Section<Hub>,
    service_domain: ServiceDomain,
    Valid(form): Valid<DomainEdit>,
) -> laravel::Result<Redirect> {
    let proxy = match picked(form.proxy.as_deref()).await? {
        Some(proxy) => proxy,
        None => Proxy::find_or_fail(service_domain.proxy_id).await?,
    };
    let hostname = service_domain.hostname.clone();
    let (address, port) = if service_domain.service_id.is_some() {
        let Some(port) = form.port else {
            invalid!(port => "Enter the port the service publishes on its server.");
        };
        (None, port)
    } else {
        let protocol = Protocol::parse(&service_domain.protocol).unwrap_or(Protocol::Http);
        let target = form.target.as_deref().unwrap_or_default();
        let (address, port) = parse_target(target, protocol, form.target_https)?;
        (Some(address), port)
    };
    let change = Change {
        proxy,
        outside: address.map(|address| (address, form.target_https)),
        port,
        public_port: form.public_port,
        srv_service: form.srv_service,
        proxied: form.proxied,
    };
    match proxies::change(&hub, service_domain, change).await? {
        Some((report, failed)) => inertia::flash(if failed { "error" } else { "toast" }, report)?,
        None => inertia::flash("toast", format!("{hostname} already was as you set it."))?,
    }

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
    let public = service_domain.scope_kind() == Scope::Public;
    let removed = service_domain.clone();
    service_domain.delete().await?;
    authentik::forget_guards_later(&hub, vec![removed])?;

    match proxies::sync_affected(&hub, proxy_id).await? {
        Ok(synced) if !public && !synced.missed.is_empty() => {
            inertia::flash("error", format!("Domain removed.\n{}", synced.missed.join("\n")))?;
        }
        Ok(_) => inertia::flash("toast", "Domain removed.")?,
        Err(error) => inertia::flash("error", format!("Domain removed, but the proxy didn't update: {error}"))?,
    }

    Ok(Redirect::back())
}
