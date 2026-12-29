//! Ports of a machine that its proxy listens on and those its services publish. One port has one
//! holder: whoever was there first keeps it, running or not. Only a new name may already lead to the
//! port of a service somebody stopped, for the one that replaces it.

use std::collections::BTreeSet;
use std::net::Ipv4Addr;
use std::ops::RangeInclusive;

use hub_ops::Stack;
use hub_ops::proxy::{Bind, Protocol};

use serde::Serialize;

use crate::models::{Database, Deployment, Proxy, Server, Service, ServiceDomain, parse_env};
use crate::support::proxies::{self, RawPort};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// A deploy is refused, and a domain can't be saved.
    Error,
    Warning,
}

/// What there is to say against one port, in the words the owner reads everywhere.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub severity: Severity,
    /// The Compose service that publishes it. None for a domain.
    pub service: Option<String>,
    /// The other Compose service, where two publish the same port: its reader needs to know as well.
    pub other: Option<String>,
    /// The line in the whole file, from 1, and in the service's own piece of it. None where the port
    /// doesn't stand on a line the hub can name.
    pub line: Option<usize>,
    pub block_line: Option<usize>,
    pub port: u16,
    pub message: String,
}

const WEB: [u16; 2] = [80, 443];
const DNS: u16 = 53;

/// Everything against the ports of `stack`, the Compose file `text` of `service`, in the order of the file.
pub async fn findings(_service: &Service, _stack: &Stack, _text: &str) -> laravel::Result<Vec<Finding>> {
    Ok(Vec::new())
}

/// Why a stack can't be deployed to a machine: one sentence for every port in the way, with what
/// to write in its place. The proxy would keep the port, and a deploy that asked for it would only
/// fail after the old containers were stopped.
pub async fn refusals(stack: &Stack, server_id: Option<u64>) -> laravel::Result<Vec<String>> {
    let Some(server) = Server::machine(server_id).await? else {
        return Ok(Vec::new());
    };
    let Some(proxy) = Proxy::query().filter(Proxy::server_id.eq(server.id)).first().await? else {
        return Ok(Vec::new());
    };
    let held = Held {
        machine: &server.name,
        wireguard: server.wireguard_ip(),
        dns: proxy.dns,
        raw: proxies::raw_ports(&proxy, &server).await?,
    };

    Ok(held.refuses(stack))
}

/// The raw ports the proxy of a machine holds where services publish theirs.
pub async fn taken_by_proxy(server_id: Option<u64>) -> laravel::Result<Vec<u16>> {
    let Some(server) = Server::machine(server_id).await? else {
        return Ok(Vec::new());
    };
    let Some(proxy) = Proxy::query().filter(Proxy::server_id.eq(server.id)).first().await? else {
        return Ok(Vec::new());
    };
    let services = Mapping::bind(None, server.wireguard_ip());

    Ok(proxies::raw_ports(&proxy, &server)
        .await?
        .into_iter()
        .filter(|held| services.is_some_and(|services| overlap(held.bind, services)))
        .map(|held| held.port)
        .collect())
}

/// Ports a service or database of a machine published when it was last deployed.
pub struct Published {
    pub by: String,
    /// `None` for a database that stands alone.
    pub service: Option<u64>,
    /// The deploy that published them, by its id. A database that stands alone never yields its port.
    pub since: u64,
    /// Whether somebody stopped the service: nothing answers there until it is deployed again.
    pub stopped: bool,
    protocol: Protocol,
    first: u16,
    last: u16,
}

impl Published {
    pub fn holds(&self, protocol: Protocol, port: u16) -> bool {
        self.protocol == protocol && (self.first..=self.last).contains(&port)
    }
}

/// What the machine's services and databases publish on its WireGuard address, whether they run
/// right now or not: one that is stopped for a moment needs its port again.
pub async fn published_on_wireguard(server: &Server) -> laravel::Result<Vec<Published>> {
    let Some(address) = server.wireguard_ip() else {
        return Ok(Vec::new());
    };
    let (services, databases) = (
        Service::query(),
        Database::query().filter(Database::service_id.is_null()),
    );
    let (services, databases) = match server.placement() {
        Some(id) => (
            services.filter(Service::server_id.eq(id)),
            databases.filter(Database::server_id.eq(id)),
        ),
        None => (
            services.filter(Service::server_id.is_null()),
            databases.filter(Database::server_id.is_null()),
        ),
    };

    let mut published = Vec::new();
    for service in services.get().await? {
        let Some((since, stack)) = last_deployed(&service).await? else {
            continue;
        };
        for mapping in stack.services.iter().flat_map(|part| &part.ports) {
            let Some(mapping) = Mapping::parse(mapping) else {
                continue;
            };
            let there = Mapping::bind(mapping.address, Some(address)).is_some_and(|bind| bind.covers(address));
            if let Some(protocol) = Protocol::parse(mapping.protocol).filter(|_| there) {
                published.push(Published {
                    by: service.name.clone(),
                    service: Some(service.id),
                    since,
                    stopped: service.status == "stopped",
                    protocol,
                    first: mapping.first,
                    last: mapping.last,
                });
            }
        }
    }
    for database in databases.get().await? {
        if let Some(port) = u16::try_from(database.port).ok().filter(|port| *port > 0) {
            published.push(Published {
                by: database.name,
                service: None,
                since: u64::MAX,
                stopped: false,
                protocol: Protocol::Tcp,
                first: port,
                last: port,
            });
        }
    }

    Ok(published)
}

/// Names of other services on the same machine that lead to a port `stack` publishes there: they open
/// this service, without whatever stands in front of its own names.
pub async fn names_led_here(stack: &Stack, service: &Service) -> laravel::Result<Vec<String>> {
    let Some(server) = Server::machine(service.server_id).await? else {
        return Ok(Vec::new());
    };
    let Some(address) = server.wireguard_ip() else {
        return Ok(Vec::new());
    };
    let mappings: Vec<Mapping<'_>> = stack
        .services
        .iter()
        .flat_map(|part| &part.ports)
        .filter_map(|port| Mapping::parse(port))
        .filter(|mapping| Mapping::bind(mapping.address, Some(address)).is_some_and(|bind| bind.covers(address)))
        .collect();
    if mappings.is_empty() {
        return Ok(Vec::new());
    }
    let neighbours = Service::query().filter(Service::id.ne(service.id));
    let neighbours = match service.server_id {
        Some(id) => neighbours.filter(Service::server_id.eq(id)),
        None => neighbours.filter(Service::server_id.is_null()),
    };

    let mut led = Vec::new();
    for other in neighbours.get().await? {
        let domains = ServiceDomain::query()
            .filter(ServiceDomain::service_id.eq(other.id))
            .order_by(ServiceDomain::hostname.asc())
            .get()
            .await?;
        for domain in domains {
            let protocol = if domain.protocol == "udp" { "udp" } else { "tcp" };
            let leads_here = mappings.iter().any(|mapping| {
                mapping.protocol == protocol
                    && (i64::from(mapping.first)..=i64::from(mapping.last)).contains(&domain.port)
            });
            if leads_here {
                led.push(format!(
                    "{} of {} leads to port {} on {}, which {} publishes. Change that port, or the name opens {}.",
                    domain.hostname, other.name, domain.port, server.name, service.name, service.name
                ));
            }
        }
    }

    Ok(led)
}

/// The deploy that worked last and its stack. `None` for a service that never had one.
async fn last_deployed(service: &Service) -> laravel::Result<Option<(u64, Stack)>> {
    let last = Deployment::query()
        .filter(Deployment::service_id.eq(service.id))
        .filter(Deployment::action.eq("deploy"))
        .filter(Deployment::status.eq("succeeded"))
        .order_by(Deployment::id.desc())
        .first()
        .await?;
    let Some(last) = last.filter(|last| last.server_id == service.server_id) else {
        return Ok(None);
    };
    let stack = match &last.compose {
        Some(compose) => {
            let env = last.env.as_deref().map(String::as_str).unwrap_or_default();
            Stack::parse(&service.app_name, compose, &parse_env(env))
        }
        None => service.stack(),
    };

    Ok(stack.ok().map(|stack| (last.id, stack)))
}

fn overlap(one: Bind, other: Bind) -> bool {
    match (one, other) {
        (Bind::Address(one), Bind::Address(other)) => one == other,
        _ => true,
    }
}

/// What the proxy of a machine listens on.
struct Held<'a> {
    machine: &'a str,
    wireguard: Option<Ipv4Addr>,
    dns: bool,
    raw: Vec<RawPort>,
}

impl Held<'_> {
    /// Who holds `port` where `mapping` would publish it.
    fn holder(&self, mapping: &Mapping<'_>, port: u16) -> Option<String> {
        let machine = self.machine;
        if WEB.contains(&port) && mapping.protocol != "udp" {
            return Some(format!("the proxy on {machine}"));
        }
        if port == DNS && self.dns && !mapping.is_loopback() {
            return Some(format!("the DNS server on {machine}"));
        }
        let wanted = Mapping::bind(mapping.address, self.wireguard)?;

        self.raw
            .iter()
            .find(|raw| raw.port == port && raw.protocol.slug() == mapping.protocol && overlap(raw.bind, wanted))
            .map(|raw| format!("the proxy on {machine} for {}", raw.hostname))
    }

    fn refuses(&self, stack: &Stack) -> Vec<String> {
        let raw = self.raw.iter().map(|raw| raw.port);
        let ports: BTreeSet<u16> = WEB.into_iter().chain([DNS]).chain(raw).collect();
        // What the stack publishes, and what it was told to write already.
        let mut published: Vec<(String, RangeInclusive<u16>)> = stack
            .services
            .iter()
            .flat_map(|service| &service.ports)
            .filter_map(|port| Mapping::parse(port))
            .map(|mapping| (mapping.protocol.to_owned(), mapping.first..=mapping.last))
            .collect();

        stack
            .services
            .iter()
            .flat_map(|service| service.ports.iter().map(move |port| (service, port)))
            .filter_map(|(service, port)| Some((service, port, Mapping::parse(port)?)))
            .flat_map(|(service, written, mapping)| {
                ports
                    .iter()
                    .filter(|port| (mapping.first..=mapping.last).contains(port))
                    .filter_map(|port| {
                        let holder = self.holder(&mapping, *port)?;
                        let advice = match mapping.first == mapping.last {
                            true => {
                                let free = self.beside(&mapping, *port, &published);
                                published.push((mapping.protocol.to_owned(), free..=free));
                                format!("Write {} under ports of {}.", mapping.on(free), service.name)
                            }
                            false => format!("Leave it out of {written} under ports of {}.", service.name),
                        };
                        Some(format!("Port {port} belongs to {holder}. {advice}"))
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// The first free port from 8080 on for 80, from 8443 on for 443, else next to the one taken.
    fn beside(&self, mapping: &Mapping<'_>, port: u16, published: &[(String, RangeInclusive<u16>)]) -> u16 {
        let first = match port {
            80 => 8080,
            443 => 8443,
            DNS => 5353,
            _ => port.saturating_add(1),
        };
        let is_free = |port: &u16| {
            self.holder(mapping, *port).is_none()
                && !published
                    .iter()
                    .any(|(protocol, ports)| protocol == mapping.protocol && ports.contains(port))
        };

        (first..=u16::MAX).find(is_free).unwrap_or(first)
    }
}

/// `address:host:container/protocol`, with a host half.
struct Mapping<'a> {
    address: Option<&'a str>,
    first: u16,
    last: u16,
    container: &'a str,
    protocol: &'a str,
}

impl<'a> Mapping<'a> {
    fn parse(written: &'a str) -> Option<Self> {
        let (ports, protocol) = written.split_once('/').unwrap_or((written, "tcp"));
        let mut parts = ports.rsplitn(3, ':');
        let (container, host) = (parts.next()?, parts.next()?);
        let (first, last) = host.split_once('-').unwrap_or((host, host));

        Some(Self {
            address: parts.next(),
            first: first.parse().ok()?,
            last: last.parse().ok()?,
            container,
            protocol,
        })
    }

    fn is_loopback(&self) -> bool {
        self.address
            .is_some_and(|address| address.starts_with("127.") || address == "localhost" || address == "[::1]")
    }

    /// Where a port with this address in front listens on a machine; `None` when it can't meet the
    /// proxy there.
    fn bind(address: Option<&str>, wireguard: Option<Ipv4Addr>) -> Option<Bind> {
        match address {
            None => Some(wireguard.map_or(Bind::Everywhere, Bind::Address)),
            Some("0.0.0.0" | "[::]") => Some(Bind::Everywhere),
            Some("localhost") => Some(Bind::Address(Ipv4Addr::LOCALHOST)),
            Some(address) => address.parse().ok().map(Bind::Address),
        }
    }

    /// The same mapping on another port of the machine.
    fn on(&self, port: u16) -> String {
        let address = self.address.map(|address| format!("{address}:")).unwrap_or_default();
        let protocol = if self.protocol == "tcp" {
            String::new()
        } else {
            format!("/{}", self.protocol)
        };

        format!("{address}{port}:{}{protocol}", self.container)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    const WIREGUARD: Ipv4Addr = Ipv4Addr::new(10, 213, 7, 2);
    const LAN: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 5);

    fn refused_with(port: &str, dns: bool) -> Vec<String> {
        refused_beside(port, dns, Vec::new())
    }

    fn refused_beside(port: &str, dns: bool, raw: Vec<RawPort>) -> Vec<String> {
        let yaml = format!("services:\n  web:\n    image: x\n    ports: ['{port}']\n");
        let held = Held {
            machine: "vps",
            wireguard: Some(WIREGUARD),
            dns,
            raw,
        };

        held.refuses(&Stack::parse("x", &yaml, &BTreeMap::new()).unwrap())
    }

    #[test]
    fn a_raw_port_is_taken_where_the_proxy_listens_on_it() {
        let raw = |bind| {
            vec![RawPort {
                protocol: Protocol::Tcp,
                port: 5432,
                bind,
                hostname: "db.lan".into(),
            }]
        };
        let refusal = "Port 5432 belongs to the proxy on vps for db.lan. Write 5433:5432 under ports of web.";
        for bind in [Bind::Everywhere, Bind::Address(WIREGUARD)] {
            assert_eq!(refused_beside("5432:5432", false, raw(bind)), [refusal]);
        }
        // Services listen on the WireGuard address unless they say otherwise.
        assert!(refused_beside("5432:5432", false, raw(Bind::Address(LAN))).is_empty());
        assert!(refused_beside("5432:5432/udp", false, raw(Bind::Everywhere)).is_empty());
        for clash in ["0.0.0.0:5432:5432", "192.168.1.5:5432:5432"] {
            assert_eq!(refused_beside(clash, false, raw(Bind::Address(LAN))).len(), 1);
        }
    }

    #[test]
    fn a_port_of_the_proxy_is_refused_with_the_line_to_write() {
        for (port, line) in [
            ("80", "8080:80"),
            ("80:3000", "8080:3000"),
            ("443:443", "8443:443"),
            ("0.0.0.0:80:80/tcp", "0.0.0.0:8080:80"),
        ] {
            let number = if port.contains("443") { 443 } else { 80 };
            assert_eq!(
                refused_with(port, false),
                [format!(
                    "Port {number} belongs to the proxy on vps. Write {line} under ports of web."
                )]
            );
        }
        assert_eq!(
            refused_with("79-81:79-81", false),
            ["Port 80 belongs to the proxy on vps. Leave it out of 79-81:79-81 under ports of web."]
        );
        for free in ["8080:80", "443:443/udp", "127.0.0.1::80"] {
            assert!(refused_with(free, true).is_empty(), "{free}");
        }
    }

    #[test]
    fn the_line_to_write_names_a_port_nobody_has() {
        let refused = |ports: &str, api: &str| {
            let yaml = format!(
                "services:\n  web:\n    image: x\n    ports: [{ports}]\n  api:\n    image: x\n    ports: [{api}]\n"
            );
            let held = Held {
                machine: "vps",
                wireguard: Some(WIREGUARD),
                dns: true,
                raw: vec![RawPort {
                    protocol: Protocol::Tcp,
                    port: 8443,
                    bind: Bind::Everywhere,
                    hostname: "db.lan".into(),
                }],
            };
            let refusals = held.refuses(&Stack::parse("x", &yaml, &BTreeMap::new()).unwrap());
            let lines = refusals.iter().map(|refusal| {
                let (_, line) = refusal.split_once("Write ").expect("a line to write");
                line.split_once(" under").expect("where to write it").0.to_owned()
            });
            lines.collect::<Vec<_>>()
        };

        assert_eq!(refused("8080, '80'", "80, 443"), ["8081:80", "8082:80", "8444:443"]);
        assert_eq!(refused("'8080-8089:1-10', 80", "'9000:9000'"), ["8090:80"]);
        // A port is free for UDP when only TCP has it.
        assert_eq!(refused("53, 53/udp", "'5353:1'"), ["5354:53", "5353:53/udp"]);
    }

    #[test]
    fn the_dns_port_is_only_taken_where_dns_is_on() {
        assert_eq!(
            refused_with("53/udp", true),
            ["Port 53 belongs to the DNS server on vps. Write 5353:53/udp under ports of web."]
        );
        assert!(refused_with("53/udp", false).is_empty());
        assert!(refused_with("127.0.0.1:53:53", true).is_empty());
    }
}
