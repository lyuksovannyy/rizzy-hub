//! The reverse proxies as the database sees them: which routes each one serves, and the DNS
//! records that point a domain at its proxy.

use std::net::IpAddr;

use hub_ops::proxy::{self, Protocol, Route};
use laravel::model::update;
use laravel::time::Timestamp;

use crate::config::hub::Hub;
use crate::models::{DnsProvider, Proxy, Server, Service, ServiceDomain};
use crate::support::dns::{self, RecordInput, Srv, Zone};

/// Pushes every route of the proxy to its server and records how that went.
pub async fn sync(hub: &Hub, proxy: &mut Proxy) -> laravel::Result<Result<String, String>> {
    let server = Server::find_or_fail(proxy.server_id).await?;
    let outcome = match routes(proxy).await? {
        Ok(routes) => {
            let config = proxy::Proxy {
                acme_email: proxy.acme_email.clone(),
                routes,
            };
            config.apply(&server.ssh(hub)).await.map_err(|error| error.to_string())
        }
        Err(error) => Err(error),
    };

    let (status, detail) = match &outcome {
        Ok(output) => ("running", output.clone()),
        Err(error) => ("failed", error.clone()),
    };
    update!(proxy {
        status,
        status_detail: Some(detail),
        synced_at: Some(Timestamp::now()),
    })
    .await?;

    Ok(outcome)
}

/// Drops a service's domains and their DNS records, then updates the proxies that served them.
pub async fn detach(hub: &Hub, service: &Service) -> laravel::Result<()> {
    let domains = ServiceDomain::query()
        .filter(ServiceDomain::service_id.eq(service.id))
        .get()
        .await?;
    let mut proxy_ids: Vec<u64> = domains.iter().map(|domain| domain.proxy_id).collect();
    proxy_ids.dedup();

    for domain in domains {
        dns::release_all(&domain.dns_owner()).await?;
        domain.delete().await?;
    }
    for id in proxy_ids {
        if let Some(mut proxy) = Proxy::find(id).await? {
            let _ = sync(hub, &mut proxy).await?;
        }
    }

    Ok(())
}

async fn routes(proxy: &Proxy) -> laravel::Result<Result<Vec<Route>, String>> {
    let domains = ServiceDomain::query()
        .filter(ServiceDomain::proxy_id.eq(proxy.id))
        .order_by(ServiceDomain::id.asc())
        .get()
        .await?;

    let mut routes = Vec::new();
    for domain in domains {
        let service = Service::find_or_fail(domain.service_id).await?;
        let Some(upstream) = upstream(&service).await? else {
            return Ok(Err(format!(
                "{} runs on a machine without a WireGuard address",
                service.name
            )));
        };
        routes.push(Route {
            id: domain.id,
            hostname: domain.hostname.clone(),
            protocol: Protocol::parse(&domain.protocol).unwrap_or(Protocol::Http),
            upstream,
            port: u16::try_from(domain.port).unwrap_or_default(),
            public_port: u16::try_from(domain.public_port).unwrap_or_default(),
        });
    }

    Ok(Ok(routes))
}

/// Where the proxy reaches a service: its machine's WireGuard address. Services on the hub's
/// own machine have one once that machine joined the network.
pub async fn upstream(service: &Service) -> laravel::Result<Option<std::net::Ipv4Addr>> {
    Ok(Server::machine(service.server_id)
        .await?
        .as_ref()
        .and_then(Server::wireguard_ip))
}

/// The address the internet reaches the proxy's server on: its public WireGuard endpoint if
/// set, otherwise its SSH host. Private and loopback addresses don't count.
pub fn public_address(server: &Server) -> Option<String> {
    let fallback = (!server.local).then_some(server.host.as_str());

    public_host(server.wg_endpoint.as_deref().or(fallback)?)
}

fn public_host(value: &str) -> Option<String> {
    let endpoint = hub_ops::wireguard::endpoint(value).ok()?;
    let host = endpoint
        .rsplit_once(':')?
        .0
        .trim_start_matches('[')
        .trim_end_matches(']');

    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) if ip.is_private() || ip.is_loopback() || ip.is_link_local() => None,
        Ok(IpAddr::V6(ip)) if ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local() => None,
        _ => Some(host.to_owned()),
    }
}

/// Creates the records a domain needs in whichever connected zone holds it: the hostname
/// pointing at the proxy, and an SRV record for raw services that name one. `Ok(None)` means
/// no connected zone holds the hostname, so the person points it themselves.
pub async fn publish_dns(
    domain: &ServiceDomain,
    proxy_server: &Server,
) -> laravel::Result<Result<Option<String>, String>> {
    let Some(address) = public_address(proxy_server) else {
        return Ok(Err(format!(
            "{} has no public address; set its public endpoint so DNS can point at it",
            proxy_server.name
        )));
    };
    let Some((provider, zone)) = find_zone(&domain.hostname).await? else {
        return Ok(Ok(None));
    };

    let protocol = Protocol::parse(&domain.protocol).unwrap_or(Protocol::Http);
    let record_type = match address.parse::<IpAddr>() {
        Ok(IpAddr::V4(_)) => "A",
        Ok(IpAddr::V6(_)) => "AAAA",
        Err(_) => "CNAME",
    };
    let mut records = vec![RecordInput {
        record_type: record_type.into(),
        name: domain.hostname.clone(),
        content: address,
        ttl: 1,
        proxied: domain.proxied && protocol == Protocol::Http,
        priority: None,
        srv: None,
        comment: None,
    }];
    if let Some(srv_service) = domain.srv_service.as_deref().filter(|_| protocol != Protocol::Http) {
        records.push(RecordInput {
            record_type: "SRV".into(),
            name: format!("_{srv_service}._{}.{}", protocol.slug(), domain.hostname),
            content: domain.hostname.clone(),
            ttl: 1,
            proxied: false,
            priority: Some(0),
            srv: Some(Srv {
                priority: 0,
                weight: 5,
                port: u16::try_from(domain.public_port).unwrap_or_default(),
                target: domain.hostname.clone(),
            }),
            comment: None,
        });
    }

    let mut created = Vec::new();
    for record in &records {
        match dns::claim(&provider, &zone, record, &domain.dns_owner()).await {
            Ok(managed) => created.push(format!("{} {}", managed.record_type, managed.name)),
            Err(error) => return Ok(Err(error.to_string())),
        }
    }

    Ok(Ok(Some(created.join(", "))))
}

/// The connected zone with the longest name the hostname falls under.
async fn find_zone(hostname: &str) -> laravel::Result<Option<(DnsProvider, Zone)>> {
    let mut best: Option<(DnsProvider, Zone)> = None;

    for provider in DnsProvider::query().get().await? {
        if !provider.provider_kind().is_supported() {
            continue;
        }
        let Ok(zones) = dns::zones(&provider).await else {
            continue;
        };
        for zone in zones {
            let holds = hostname == zone.name || hostname.ends_with(&format!(".{}", zone.name));
            let longer = best.as_ref().is_none_or(|(_, b)| zone.name.len() > b.name.len());
            if holds && longer {
                best = Some((provider.clone(), zone));
            }
        }
    }

    Ok(best)
}

#[cfg(test)]
mod tests {
    use super::public_host;

    #[test]
    fn dns_points_at_the_public_side_only() {
        assert_eq!(public_host("203.0.113.7").as_deref(), Some("203.0.113.7"));
        assert_eq!(public_host("192.168.1.5"), None);
        assert_eq!(public_host("127.0.0.1"), None);
        assert_eq!(public_host("vps.example.com:51820").as_deref(), Some("vps.example.com"));
        assert_eq!(public_host("[2001:db8::1]:51820").as_deref(), Some("2001:db8::1"));
        assert_eq!(public_host("fd00::1"), None);
    }
}
