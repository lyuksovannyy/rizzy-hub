//! Ports of a machine that its proxy listens on, so no service may publish them there.

use hub_ops::Stack;

use crate::models::{Proxy, Server};

const WEB: [u16; 2] = [80, 443];
const DNS: u16 = 53;

/// Why a stack can't be deployed to a machine: one sentence for every port in the way, with what
/// to write in its place. The proxy would keep the port, and a deploy that asked for it would only
/// fail after the old containers were stopped.
pub async fn refusals(stack: &Stack, server_id: Option<u64>) -> laravel::Result<Vec<String>> {
    let Some(server) = Server::machine(server_id).await? else {
        return Ok(Vec::new());
    };
    let proxy = Proxy::query().filter(Proxy::server_id.eq(server.id)).first().await?;

    Ok(proxy.map_or_else(Vec::new, |proxy| refused(stack, proxy.dns, &server.name)))
}

fn refused(stack: &Stack, dns: bool, machine: &str) -> Vec<String> {
    let held = |mapping: &Mapping<'_>, port: u16| match port {
        DNS => dns && !mapping.is_loopback(),
        _ => mapping.protocol != "udp",
    };

    stack
        .services
        .iter()
        .flat_map(|service| service.ports.iter().map(move |port| (service, port)))
        .filter_map(|(service, port)| Some((service, port, Mapping::parse(port)?)))
        .flat_map(|(service, written, mapping)| {
            WEB.into_iter()
                .chain([DNS])
                .filter(|port| (mapping.first..=mapping.last).contains(port) && held(&mapping, *port))
                .map(|port| {
                    let holder = if port == DNS { "DNS server" } else { "proxy" };
                    let advice = match mapping.first == mapping.last {
                        true => format!("Write {} under ports of {}.", mapping.beside(port), service.name),
                        false => format!("Leave it out of {written} under ports of {}.", service.name),
                    };
                    format!("Port {port} belongs to the {holder} on {machine}. {advice}")
                })
                .collect::<Vec<_>>()
        })
        .collect()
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

    /// The same mapping on a port next to the one that is taken: 8080 for 80, 8443 for 443.
    fn beside(&self, port: u16) -> String {
        let free = if port == DNS { 5353 } else { 8000 + port };
        let free = if port == 80 { 8080 } else { free };
        let address = self.address.map(|address| format!("{address}:")).unwrap_or_default();
        let protocol = if self.protocol == "tcp" {
            String::new()
        } else {
            format!("/{}", self.protocol)
        };

        format!("{address}{free}:{}{protocol}", self.container)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn refused_with(port: &str, dns: bool) -> Vec<String> {
        let yaml = format!("services:\n  web:\n    image: x\n    ports: ['{port}']\n");

        refused(&Stack::parse("x", &yaml, &BTreeMap::new()).unwrap(), dns, "vps")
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
