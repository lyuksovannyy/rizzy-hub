use hub_ops::proxy::{self, Protocol};
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::http::handlers::proxy_routes::parse_target;
use crate::models::{Proxy, Server, ServiceDomain};
use crate::support::proxies;
use crate::support::proxy_ports::Finding;

#[laravel::query]
pub struct Asked {
    /// `tcp` or `udp`: a web route opens no port of its own.
    pub protocol: String,
    /// As typed: `192.168.1.20:25565`. An empty field arrives as nothing.
    pub target: Option<String>,
    /// As typed. Empty means the same as the target's port.
    pub public_port: Option<String>,
    /// The typed name of a new route: its ending decides where the port is opened.
    pub hostname: Option<String>,
    /// The route that is edited, by its UUID.
    pub domain: Option<String>,
}

/// What is against `proxy` opening the public port of an outside route. Asked for while it is typed: what
/// isn't whole yet has no answer.
pub async fn index(proxy: Proxy, Query(asked): Query<Asked>) -> laravel::Result<Json<Value>> {
    let edited = match asked.domain.as_deref().filter(|uuid| !uuid.is_empty()) {
        Some(uuid) => match ServiceDomain::by_uuid(uuid).await? {
            Some(domain) if domain.service_id.is_none() => Some(domain),
            _ => laravel::abort!(404),
        },
        None => None,
    };
    let finding = Box::pin(against(&proxy, &asked, edited.as_ref())).await?;

    Ok(Json(json!({ "public_finding": finding })))
}

async fn against(proxy: &Proxy, asked: &Asked, edited: Option<&ServiceDomain>) -> laravel::Result<Option<Finding>> {
    let raw = Protocol::parse(&asked.protocol).filter(|protocol| *protocol != Protocol::Http);
    let target = asked.target.as_deref().unwrap_or_default();
    let Some(protocol) = raw else {
        return Ok(None);
    };
    let (upstream, port) = parse_target(target, protocol, false).ok().unzip();
    let public_port = match (asked.public_port.as_deref().map(str::trim).unwrap_or_default(), port) {
        ("", Some(port)) => port,
        ("", None) => return Ok(None),
        // Judged by itself: the target stands below it in the form.
        (typed, _) => match typed.parse::<u16>() {
            Ok(typed) if typed > 0 => i64::from(typed),
            _ => return Ok(None),
        },
    };
    let scope = match edited {
        // Its proxy has the port open already.
        Some(domain) if domain.proxy_id == proxy.id && domain.public_port == public_port => return Ok(None),
        Some(domain) => domain.scope_kind(),
        None => {
            let hostname = asked.hostname.as_deref().unwrap_or_default().trim();
            let hostname = hostname.trim_end_matches('.').to_ascii_lowercase();
            // One that has only begun would pass for one on the internet.
            if !proxy::is_valid_hostname(&hostname) {
                return Ok(None);
            }
            proxies::scope_for(&hostname)
        }
    };

    let server = Server::find_or_fail(proxy.server_id).await?;
    let route = proxies::raw_route_to(upstream, protocol, scope, port.unwrap_or_default(), public_port);

    proxies::against_public_port(proxy, &server, &route, None).await
}
