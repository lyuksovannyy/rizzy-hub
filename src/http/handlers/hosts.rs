use std::collections::HashMap;

use laravel::inertia::{self, Page, props};
use laravel::time::{Timestamp, ToSpan};
use serde_json::{Value, json};

use crate::models::{Certificate, DnsProvider, ManagedDnsRecord, Project, Proxy, Server, Service, ServiceDomain};
use crate::support::guards::{self, Wanted};
use crate::support::{authentik, authentik_setup, dns};

/// Every hostname of every proxy in one flat list. The DNS zones they are sorted under are read
/// live, so they follow once the page is there.
pub async fn index() -> laravel::Result<Page> {
    let domains = ServiceDomain::query()
        .order_by(ServiceDomain::hostname.asc())
        .get()
        .await?;
    let services = by_id(Service::query().get().await?, |service| service.id);
    let projects = by_id(Project::query().get().await?, |project| project.id);
    let servers = by_id(Server::query().get().await?, |server| server.id);
    let all = Proxy::query().order_by(Proxy::id.asc()).get().await?;
    let certificates = Certificate::query().get().await?;
    let mut records: HashMap<String, Vec<String>> = HashMap::new();
    for record in ManagedDnsRecord::query().get().await? {
        records
            .entry(record.owner)
            .or_default()
            .push(format!("{} {}", record.record_type, record.name));
    }

    let mut hosts = Vec::new();
    for domain in domains {
        let Some(proxy) = all.iter().find(|proxy| proxy.id == domain.proxy_id) else {
            continue;
        };
        let service = domain.service_id.and_then(|id| services.get(&id));
        let project = service.and_then(|service| projects.get(&service.project_id));
        let Some(server) = servers.get(&proxy.server_id) else {
            continue;
        };
        hosts.push(json!({
            "uuid": domain.uuid,
            "hostname": domain.hostname,
            "protocol": domain.protocol,
            "scope": domain.scope,
            "port": domain.port,
            "public_port": domain.public_port,
            "target_host": domain.target_host,
            "target_https": domain.target_https,
            "srv_service": domain.srv_service,
            "proxied": domain.proxied,
            "managed": domain.managed,
            "created_at": domain.created_at,
            "guard": guard(&domain, proxy).await?,
            "authentik": domain.authentik_id.and_then(|id| services.get(&id)).map(|s| s.uuid),
            "certificate": certificate(&domain, &certificates),
            "records": records.get(&domain.dns_owner()).cloned().unwrap_or_default(),
            "service": service.map(|s| json!({ "uuid": s.uuid, "name": s.name })),
            "project": project.map(|p| json!({ "uuid": p.uuid, "name": p.name })),
            "server": { "uuid": server.uuid, "name": server.name },
            "proxy_status": proxy.status,
        }));
    }
    let proxies: Vec<_> = all
        .iter()
        .filter_map(|proxy| {
            let server = servers.get(&proxy.server_id)?;
            Some(json!({ "uuid": proxy.uuid, "server": server.name, "lan_address": proxy.lan_address }))
        })
        .collect();
    let installs = installs(&services, &projects).await?;

    Ok(inertia::render(
        "Hosts/Index",
        props! { hosts, proxies, installs, zones => inertia::defer(zones) },
    ))
}

fn by_id<T>(rows: Vec<T>, id: impl Fn(&T) -> u64) -> HashMap<u64, T> {
    rows.into_iter().map(|row| (id(&row), row)).collect()
}

/// Whether a visitor meets a sign-in first, and `closed` when nothing can answer it, which the
/// proxy turns into a 503. What counts is what the proxy took, not what it should do: until it
/// did, that is `pending`. `setup` is a new guard its Authentik doesn't know yet: still open.
pub(super) async fn guard(domain: &ServiceDomain, proxy: &Proxy) -> laravel::Result<&'static str> {
    let wanted = match guards::wanted(domain).await? {
        Wanted::Open => return Ok("open"),
        Wanted::SettingUp => return Ok("setup"),
        Wanted::Guard(wanted) => wanted,
    };
    let guard = match &proxy.guards {
        // Nobody wrote it down yet: a hub that was just updated does within a minute...
        None => Some(&wanted),
        Some(told) => told
            .settled()
            .and_then(|taken| taken.iter().find(|guard| guard.domain == domain.uuid)),
    };

    Ok(match guard.map(|guard| &guard.asks) {
        Some(Some(_)) => "guarded",
        Some(None) => "closed",
        None => "pending",
    })
}

/// The certificate the proxy serves for a host, chosen the way `proxies::config` does it. A raw
/// port has none; one the proxy fetches itself is `proxy`, because the hub never sees it.
fn certificate(domain: &ServiceDomain, certificates: &[Certificate]) -> Option<Value> {
    if domain.protocol != "http" {
        return None;
    }
    let named = |name: String| certificates.iter().find(|c| c.name == name);
    let found = if domain.scope == "public" {
        let parent = domain.hostname.split_once('.').map_or("", |(_, parent)| parent);
        [parent, &domain.hostname]
            .into_iter()
            .filter_map(|base| named(format!("*.{base}")))
            .find(|c| !c.cert_pem.is_empty() && c.expires_at.is_some_and(|at| at > Timestamp::now()))
    } else if domain.scope == "internal" {
        named(format!("local:{}:{}", domain.proxy_id, domain.hostname))
    } else {
        named(format!("local:{}", domain.proxy_id)).filter(|c| c.domains.split(',').any(|n| n == domain.hostname))
    };

    Some(match found {
        Some(found) => json!({ "state": certificate_state(found), "expires_at": found.expires_at }),
        None if domain.scope == "public" => json!({ "state": "proxy", "expires_at": null }),
        None => json!({ "state": "waiting", "expires_at": null }),
    })
}

/// The hub renews a month ahead, so three weeks left means that renewing keeps failing.
pub(super) fn certificate_state(certificate: &Certificate) -> &'static str {
    let now = Timestamp::now();
    match certificate.expires_at {
        _ if certificate.cert_pem.is_empty() && certificate.error.is_some() => "failed",
        _ if certificate.cert_pem.is_empty() => "waiting",
        Some(at) if at <= now => "expired",
        Some(at) if at <= now + (21 * 24).hours() => "expiring",
        _ => "valid",
    }
}

/// The Authentik installs that can stand in front of a host, and why one can't.
async fn installs(services: &HashMap<u64, Service>, projects: &HashMap<u64, Project>) -> laravel::Result<Vec<Value>> {
    let mut found: Vec<_> = services.values().filter(|s| authentik::is_authentik(s)).collect();
    found.sort_by_key(|service| service.id);

    let mut installs = Vec::new();
    for install in found {
        installs.push(json!({
            "uuid": install.uuid,
            "name": install.name,
            "project": projects.get(&install.project_id).map(|p| p.name.as_str()),
            "blocked": authentik_setup::ready(install).await?.err(),
        }));
    }

    Ok(installs)
}

/// The names of every zone the connected DNS accounts hold, and the accounts that didn't answer.
async fn zones() -> laravel::Result<Value> {
    let (mut names, mut unread) = (Vec::new(), Vec::new());
    for provider in DnsProvider::query().order_by(DnsProvider::name.asc()).get().await? {
        match dns::zones(&provider).await {
            Ok(zones) => names.extend(zones.into_iter().map(|zone| zone.name)),
            Err(_) => unread.push(provider.name),
        }
    }

    Ok(json!({ "names": names, "unread": unread }))
}
