//! Ports of a machine that its proxy listens on and those its services publish. One port has one
//! holder: whoever was there first keeps it, running or not.

use std::collections::BTreeSet;
use std::net::Ipv4Addr;

use hub_ops::Stack;
use hub_ops::proxy::{Bind, Protocol};

use crate::models::{Database, Deployment, Proxy, Server, Service, parse_env};
use crate::support::proxies::{self, RawPort};

const WEB: [u16; 2] = [80, 443];
const DNS: u16 = 53;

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
        let Some(stack) = last_deployed(&service).await? else {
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
                protocol: Protocol::Tcp,
                first: port,
                last: port,
            });
        }
    }

    Ok(published)
}

/// The stack of the last deploy that worked. `None` for a service that never had one.
async fn last_deployed(service: &Service) -> laravel::Result<Option<Stack>> {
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

    Ok(stack.ok())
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
                            true => format!(
                                "Write {} under ports of {}.",
                                mapping.on(self.beside(&mapping, *port)),
                                service.name
                            ),
                            false => format!("Leave it out of {written} under ports of {}.", service.name),
                        };
                        Some(format!("Port {port} belongs to {holder}. {advice}"))
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// A port next to the one that is taken: 8080 for 80, 8443 for 443, else the next free one.
    fn beside(&self, mapping: &Mapping<'_>, port: u16) -> u16 {
        match port {
            80 => 8080,
            443 => 8443,
            DNS => 5353,
            _ => (port..u16::MAX)
                .map(|port| port + 1)
                .find(|port| self.holder(mapping, *port).is_none())
                .unwrap_or(8080),
        }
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
    fn the_dns_port_is_only_taken_where_dns_is_on() {
        assert_eq!(
            refused_with("53/udp", true),
            ["Port 53 belongs to the DNS server on vps. Write 5353:53/udp under ports of web."]
        );
        assert!(refused_with("53/udp", false).is_empty());
        assert!(refused_with("127.0.0.1:53:53", true).is_empty());
    }
}
