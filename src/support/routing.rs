//! Who holds which host name, and which proxy serves one. Nobody is asked for the proxy: the
//! reach of a name and the machine of its service decide.

use hub_ops::proxy::Scope;
use laravel::db;
use laravel::str::Uuid;
use serde::Serialize;

use crate::models::{Project, Proxy, Server, Service, ServiceDomain};
use crate::support::proxies::public_address;

/// A host name somebody has already.
#[derive(Clone, Debug, Serialize)]
pub struct Claim {
    pub hostname: String,
    /// Nothing for a service's own .internal name that no proxy serves yet.
    pub protocol: Option<String>,
    /// Who has it, in words.
    pub holder: String,
    /// The service that has it; nothing for an outside route.
    pub service: Option<Uuid>,
    #[serde(skip)]
    pub proxy_id: Option<u64>,
}

pub const OUTSIDE: &str = "an outside route";

/// Every host name that is taken: those of services and outside routes, and the .internal names
/// the hub keeps for its services.
pub async fn claims() -> laravel::Result<Vec<Claim>> {
    let projects = Project::query().get().await?;
    let services: Vec<(u64, Uuid, String, u64, Option<String>)> = db::table("services")
        .select(["id", "uuid", "name", "project_id", "internal_host"])
        .get()
        .await?;
    let holder = |(id, _, name, project_id, _): &(u64, Uuid, String, u64, Option<String>)| {
        let shared = services.iter().any(|(other, _, same, ..)| other != id && same == name);
        match projects.iter().find(|project| project.id == *project_id) {
            Some(project) if shared => format!("{name} in {}", project.name),
            _ => name.clone(),
        }
    };

    let mut claims: Vec<Claim> = Vec::new();
    for domain in ServiceDomain::query()
        .order_by(ServiceDomain::hostname.asc())
        .get()
        .await?
    {
        let service = domain
            .service_id
            .and_then(|id| services.iter().find(|(known, ..)| *known == id));
        claims.push(Claim {
            hostname: domain.hostname,
            protocol: Some(domain.protocol),
            holder: service.map_or_else(|| OUTSIDE.to_owned(), holder),
            service: service.map(|(_, uuid, ..)| *uuid),
            proxy_id: Some(domain.proxy_id),
        });
    }
    for service in &services {
        if let Some(hostname) = &service.4
            && !claims.iter().any(|claim| claim.hostname == *hostname)
        {
            claims.push(Claim {
                hostname: hostname.clone(),
                protocol: None,
                holder: holder(service),
                service: Some(service.1),
                proxy_id: None,
            });
        }
    }

    Ok(claims)
}

/// The proxy that serves `hostname` for a service on the machine `server_id` (`None` is the hub's
/// own). `Err` says why no proxy can. A proxy whose last update failed counts too: that may have
/// been one refused route.
pub async fn proxy_for(
    server_id: Option<u64>,
    service: Option<&Service>,
    hostname: &str,
    scope: Scope,
) -> laravel::Result<Result<Proxy, String>> {
    // DNS gives one address for a name, so its second port goes where the first one is...
    if let Some(service) = service
        && let Some(served) = ServiceDomain::query()
            .filter(ServiceDomain::service_id.eq(service.id))
            .filter(ServiceDomain::hostname.eq(hostname))
            .first()
            .await?
    {
        return Ok(Ok(Proxy::find_or_fail(served.proxy_id).await?));
    }
    let own = Server::machine(server_id).await?.map(|machine| machine.id);
    let proxies = Proxy::query()
        .with(Proxy::server)
        .order_by(Proxy::id.asc())
        .get()
        .await?;

    Ok(match best(&proxies, own, scope) {
        Some(proxy) => Ok(proxy.clone()),
        None if proxies.is_empty() => {
            Err("No proxy is installed yet. Install one under Proxies in Network.".to_owned())
        }
        None => Err("None of your proxies has a public address, so the internet can't reach this name.".to_owned()),
    })
}

/// The best proxy of all for a name with this reach: near the service, then the gateway's, where
/// every machine leads, then the oldest.
fn best(proxies: &[Proxy], own: Option<u64>, scope: Scope) -> Option<&Proxy> {
    let beside = |proxy: &&Proxy| Some(proxy.server_id) == own;
    let on_gateway = |proxy: &&Proxy| proxy.server.wg_gateway;
    let nearest = |fits: &dyn Fn(&&Proxy) -> bool, second: &dyn Fn(&&Proxy) -> bool| {
        let fitting = || proxies.iter().filter(|proxy| fits(proxy));
        fitting()
            .find(beside)
            .or_else(|| fitting().find(second))
            .or_else(|| fitting().next())
    };

    match scope {
        Scope::Public => nearest(&|proxy| public_address(&proxy.server).is_some(), &on_gateway),
        // Without one on a home network the name still leads somewhere inside WireGuard...
        Scope::Lan => nearest(&|proxy| proxy.lan_ip().is_some(), &|proxy| proxy.dns)
            .or_else(|| best(proxies, own, Scope::Internal)),
        Scope::Internal => nearest(&|_| true, &on_gateway),
    }
}

/// Whether a device on the home network can open a .lan or .home name that `serving` serves: a DNS
/// server there answers it with an address such a device reaches.
pub async fn is_on_lan(serving: &Proxy) -> laravel::Result<bool> {
    let Some(address) = serving.lan_ip() else {
        return Ok(false);
    };
    let network = |address: std::net::Ipv4Addr| address.octets()[..3].to_vec();

    Ok(Proxy::query()
        .filter(Proxy::dns.eq(true))
        .get()
        .await?
        .iter()
        .filter_map(Proxy::lan_ip)
        .any(|asked| network(asked) == network(address)))
}
