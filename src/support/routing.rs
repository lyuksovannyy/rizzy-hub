//! Who holds which host name, and which proxy serves one. Nobody is asked for the proxy: the
//! reach of a name and the machine of its service decide.

use hub_ops::proxy::Scope;
use laravel::db;
use laravel::str::Uuid;
use laravel::validation::InvalidInput;
use serde::Serialize;

use crate::config::hub::Hub;
use crate::models::{Project, Proxy, Server, Service, ServiceDomain};
use crate::support::proxies::{self, Change, lan_side, public_address};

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
        Scope::Lan => nearest(&|proxy| lan_side(proxy).is_some(), &|proxy| proxy.dns)
            .or_else(|| best(proxies, own, Scope::Internal)),
        Scope::Internal => nearest(&|_| true, &on_gateway),
    }
}

/// What becomes of the names of a proxy that goes. Those the hub gave out itself come back with
/// the next deploy of their service.
#[derive(Default)]
pub struct Rehoming {
    /// The services' names, each with the proxy that takes it.
    pub moves: Vec<(ServiceDomain, Proxy)>,
    /// Outside routes: where they lead means something only from this machine.
    pub outside: Vec<String>,
    /// Services' names that no other proxy can serve.
    pub nowhere: Vec<String>,
}

impl Rehoming {
    /// Why the proxy can't go yet.
    pub fn refusal(&self) -> Option<String> {
        if !self.outside.is_empty() {
            return Some(format!(
                "Outside routes are reached from this machine: {}. Move or remove them first.",
                listed(&self.outside)
            ));
        }

        (!self.nowhere.is_empty()).then(|| {
            format!(
                "No other proxy can serve {}. Remove it there first, or install another proxy.",
                listed(&self.nowhere)
            )
        })
    }
}

fn listed(names: &[String]) -> String {
    match names.len() {
        0..=3 => names.join(", "),
        more => format!("{} and {} more", names[..3].join(", "), more - 3),
    }
}

/// Where each name of `leaving` would go.
pub async fn rehoming(leaving: &Proxy) -> laravel::Result<Rehoming> {
    let others = Proxy::query()
        .with(Proxy::server)
        .filter(Proxy::id.ne(leaving.id))
        .order_by(Proxy::id.asc())
        .get()
        .await?;
    let answered = others.iter().any(|proxy| proxy.dns);

    let mut rehoming = Rehoming::default();
    for domain in ServiceDomain::query()
        .filter(ServiceDomain::proxy_id.eq(leaving.id))
        .filter(ServiceDomain::managed.eq(false))
        .order_by(ServiceDomain::hostname.asc())
        .get()
        .await?
    {
        let Some(service) = domain.service_id else {
            rehoming.outside.push(domain.hostname);
            continue;
        };
        let scope = domain.scope_kind();
        let own = Server::machine(Service::find_or_fail(service).await?.server_id).await?;
        let next = best(&others, own.map(|machine| machine.id), scope)
            // One that isn't on a home network needs a DNS server that leads there.
            .filter(|proxy| scope != Scope::Lan || answered || lan_side(proxy).is_some());
        match next {
            Some(proxy) => rehoming.moves.push((domain, proxy.clone())),
            None => rehoming.nowhere.push(domain.hostname),
        }
    }

    Ok(rehoming)
}

/// Moves every name of a proxy that goes to another one, each served there before its DNS follows.
/// `leaving` itself hears nothing: whoever calls stops it, or knows that it is gone. Answers with
/// what happened, one line for each. `Err` says what holds the proxy back; what moved until then
/// stays moved.
pub async fn rehome(hub: &Hub, leaving: &Proxy) -> laravel::Result<Result<Vec<String>, String>> {
    let rehoming = rehoming(leaving).await?;
    if let Some(refusal) = rehoming.refusal() {
        return Ok(Err(refusal));
    }

    let mut report = Vec::new();
    for (domain, to) in rehoming.moves {
        let (id, hostname, server) = (domain.id, domain.hostname.clone(), to.server.name.clone());
        let change = Change {
            proxy: to,
            outside: None,
            port: domain.port,
            container_port: domain.container_port.and_then(|port| u16::try_from(port).ok()),
            public_port: Some(domain.public_port),
            srv_service: domain.srv_service.clone(),
            proxied: domain.proxied,
        };
        let said = match proxies::hand_over(hub, domain, change).await {
            Ok(done) => done.map(|(said, _)| said).unwrap_or_default(),
            Err(error) => match error.downcast_ref::<InvalidInput>() {
                Some(refused) => refused.to_string(),
                None => return Err(error),
            },
        };
        // A move that failed left it where it was, and says so in words.
        if ServiceDomain::find(id)
            .await?
            .is_some_and(|now| now.proxy_id == leaving.id)
        {
            report.push(format!("{hostname} can't move to {server}: {said}"));
            return Ok(Err(report.join("\n")));
        }
        report.push(said);
    }

    Ok(Ok(report))
}
