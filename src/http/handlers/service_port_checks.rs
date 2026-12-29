use hub_ops::proxy::{self, Protocol, Scope, Upstream};
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::models::{Proxy, Server, Service, ServiceDomain};
use crate::support::proxy_ports::{self, Finding};
use crate::support::{port_pairs, proxies, routing};

#[laravel::query]
pub struct Asked {
    /// As typed: `8080` or `8080:80`. An empty field arrives as nothing.
    pub port: Option<String>,
    /// `http`, `tcp` or `udp`.
    pub protocol: String,
    /// Raw names only, as typed. Empty means the same as `port`.
    pub public_port: Option<String>,
    /// The typed name of a new domain: its ending decides which proxy opens the public port, and where.
    pub hostname: Option<String>,
    /// The domain that is edited, by its UUID.
    pub domain: Option<String>,
}

/// What is against leading a name of the service to a port. Asked for while it is typed: what isn't a
/// port yet has no answer.
pub async fn index(service: Service, Query(asked): Query<Asked>) -> laravel::Result<Json<Value>> {
    let edited = match asked.domain.as_deref().filter(|uuid| !uuid.is_empty()) {
        Some(uuid) => match ServiceDomain::by_uuid(uuid).await? {
            Some(domain) if domain.service_id == Some(service.id) => Some(domain),
            _ => laravel::abort!(404),
        },
        None => None,
    };
    let typed = port_pairs::parse_pair(asked.port.as_deref().unwrap_or_default()).zip(Protocol::parse(&asked.protocol));
    let Some(((port, _), protocol)) = typed else {
        return Ok(Json(json!({ "finding": null, "public_finding": null })));
    };

    let finding = Box::pin(proxy_ports::finding_for_name(&service, port, protocol, edited.as_ref())).await?;
    let public_finding = match protocol {
        Protocol::Http => None,
        raw => Box::pin(against_public_port(&service, &asked, port, raw, edited.as_ref())).await?,
    };

    Ok(Json(json!({ "finding": finding, "public_finding": public_finding })))
}

async fn against_public_port(
    service: &Service,
    asked: &Asked,
    port: u16,
    protocol: Protocol,
    edited: Option<&ServiceDomain>,
) -> laravel::Result<Option<Finding>> {
    let typed = asked.public_port.as_deref().map(str::trim).unwrap_or_default();
    let public_port = match typed {
        "" => port,
        typed => match typed.parse::<u16>() {
            Ok(public_port) if public_port > 0 => public_port,
            _ => return Ok(None),
        },
    };
    let Some((proxy, scope)) = opened_by(service, asked, edited).await? else {
        return Ok(None);
    };
    if edited.is_some_and(|domain| domain.public_port == i64::from(public_port)) {
        return Ok(None);
    }

    let server = Server::find_or_fail(proxy.server_id).await?;
    let upstream = proxies::upstream(service).await?.map(Upstream::from);
    let route = proxies::raw_route_to(upstream, protocol, scope, i64::from(port), i64::from(public_port));

    proxies::against_public_port(&proxy, &server, &route, Some(service)).await
}

/// The proxy that opens the public port, and for whom. None for a name that has only begun, which would
/// pass for one on the internet.
async fn opened_by(
    service: &Service,
    asked: &Asked,
    edited: Option<&ServiceDomain>,
) -> laravel::Result<Option<(Proxy, Scope)>> {
    if let Some(domain) = edited {
        let proxy = Proxy::find_or_fail(domain.proxy_id).await?;
        return Ok(Some((proxy, domain.scope_kind())));
    }
    let hostname = asked.hostname.as_deref().unwrap_or_default();
    let hostname = hostname.trim().trim_end_matches('.').to_ascii_lowercase();
    if !proxy::is_valid_hostname(&hostname) {
        return Ok(None);
    }
    let scope = proxies::scope_for(&hostname);
    let proxy = routing::proxy_for(service.server_id, Some(service), &hostname, scope).await?;

    Ok(proxy.ok().map(|proxy| (proxy, scope)))
}
