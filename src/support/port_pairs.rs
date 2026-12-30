//! The port of a service's domain as a pair, like in a Compose file: the port on its machine, then
//! the one in the container behind it.

use std::net::Ipv4Addr;

use hub_ops::Stack;
use hub_ops::database::Engine;
use hub_ops::proxy::Protocol;

use crate::models::Service;
use crate::support::{databases, proxies};

/// Reads `8080:80`, or `8080` with nothing said about the container.
pub fn parse_pair(typed: &str) -> Option<(u16, Option<u16>)> {
    let port = |text: &str| text.trim().parse::<u16>().ok().filter(|port| *port > 0);

    match typed.split_once(':') {
        Some((host, container)) => Some((port(host)?, Some(port(container)?))),
        None => Some((port(typed)?, None)),
    }
}

/// Neighbouring ports a Compose file publishes on its machine, mostly just one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Published {
    host: u16,
    container: u16,
    /// How many follow the first one.
    more: u16,
    udp: bool,
    /// The only address it is published on, when the proxy doesn't reach the service there.
    elsewhere: Option<String>,
    /// The part of the Compose file that publishes them, and whether it runs a database.
    part: String,
    is_database: bool,
}

impl Published {
    /// What a `ports:` entry says. The proxy comes to `reached`, the machine's WireGuard address,
    /// where an entry without an address is published too.
    fn parse(mapping: &str, reached: Option<Ipv4Addr>) -> Option<Self> {
        let (ports, protocol) = mapping.split_once('/').unwrap_or((mapping, "tcp"));
        let (container, host, address) = match ports.rsplitn(3, ':').collect::<Vec<_>>()[..] {
            [container, host] => (container, host, None),
            [container, host, address] => (container, host, Some(address)),
            _ => return None,
        };
        let udp = match protocol.to_ascii_lowercase().as_str() {
            "tcp" => false,
            "udp" => true,
            _ => return None,
        };
        // Not `[::]`, which both engines open for IPv6 alone.
        let reaches = |address: &&str| *address == "0.0.0.0" || reached.is_some_and(|ip| ip.to_string() == *address);
        let range = |text: &str| -> Option<(u16, u16)> {
            let (first, last) = text.split_once('-').unwrap_or((text, text));
            let (first, last): (u16, u16) = (first.parse().ok()?, last.parse().ok()?);
            Some((first, last.checked_sub(first)?))
        };
        let ((host, more), (container, inside)) = (range(host)?, range(container)?);

        (more == inside).then_some(Self {
            host,
            container,
            more,
            udp,
            elsewhere: address.filter(|address| !reaches(address)).map(str::to_owned),
            part: String::new(),
            is_database: false,
        })
    }

    pub fn is_reached(&self) -> bool {
        self.elsewhere.is_none()
    }

    fn container_behind(&self, port: u16) -> Option<u16> {
        let offset = port.checked_sub(self.host).filter(|offset| *offset <= self.more)?;

        self.container.checked_add(offset)
    }
}

impl std::fmt::Display for Published {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let range = |first: u16| match self.more {
            0 => first.to_string(),
            more => format!("{first}-{}", first.saturating_add(more)),
        };
        let address = self.elsewhere.iter().map(|address| format!("{address}:"));
        let protocol = if self.udp { "/udp" } else { "" };

        write!(
            f,
            "{}{}:{}{protocol}",
            address.collect::<String>(),
            range(self.host),
            range(self.container)
        )
    }
}

/// What a Compose file publishes, what the proxy reaches first.
pub fn published_in(stack: &Stack, reached: Option<Ipv4Addr>) -> Vec<Published> {
    let mut published: Vec<_> = stack
        .services
        .iter()
        .flat_map(|service| service.ports.iter().map(move |mapping| (service, mapping)))
        .filter_map(|(service, mapping)| {
            Some(Published {
                part: service.name.clone(),
                is_database: Engine::detect(&service.image).is_some(),
                ..Published::parse(mapping, reached)?
            })
        })
        .collect();
    published.sort_by_key(|entry| !entry.is_reached());

    published
}

/// What the saved Compose file of a service publishes. `None` when it can't be read.
pub async fn published_by(service: &Service) -> laravel::Result<Option<Vec<Published>>> {
    if service.compose.trim().is_empty() {
        return Ok(Some(Vec::new()));
    }

    let reached = proxies::upstream(service).await?;

    Ok(databases::links(service)
        .await?
        .stack(service)
        .ok()
        .map(|stack| published_in(&stack, reached)))
}

/// The container's port behind `port` on the machine.
pub fn container_behind(published: &[Published], port: i64, protocol: Protocol) -> Option<u16> {
    entry_for(published, u16::try_from(port).ok()?, protocol).map(|(_, container)| container)
}

/// Whether the proxy finds the service at `port` of its machine.
pub fn is_reached(published: &[Published], port: i64, protocol: Protocol) -> bool {
    let entry = u16::try_from(port)
        .ok()
        .and_then(|port| entry_for(published, port, protocol));

    entry.is_some_and(|(entry, _)| entry.is_reached())
}

fn entry_for(published: &[Published], port: u16, protocol: Protocol) -> Option<(&Published, u16)> {
    published
        .iter()
        .filter(|entry| entry.udp == (protocol == Protocol::Udp))
        .find_map(|entry| Some((entry, entry.container_behind(port)?)))
}

/// Without the ports of databases, unless the proxy reaches nothing else by TCP: a dependency starts first,
/// so its port comes first, and no database answers a browser.
pub fn for_browsers(mut published: Vec<Published>) -> Vec<Published> {
    if reached_by_tcp(&published).any(|entry| !entry.is_database) {
        published.retain(|entry| !entry.is_database);
    }

    published
}

/// The part of the Compose file that has the TCP port `port` on the machine.
pub fn part_at(published: &[Published], port: i64) -> Option<&str> {
    let (entry, _) = entry_for(published, u16::try_from(port).ok()?, Protocol::Tcp)?;

    Some(&entry.part)
}

/// Where a name goes whose port is gone: to the same port of the container, else to the first one, of
/// `part` before any other.
pub fn successor(published: &[Published], part: Option<&str>, container: Option<u16>) -> Option<(u16, u16)> {
    let of_part: Vec<Published> = published
        .iter()
        .filter(|entry| Some(entry.part.as_str()) == part)
        .cloned()
        .collect();

    [of_part.as_slice(), published].into_iter().find_map(|among| {
        container
            .and_then(|port| pair_to(among, port))
            .or_else(|| first_web_port(among))
    })
}

/// The first single TCP port, where a service most likely answers a browser, or else the first one of a
/// range.
pub fn first_web_port(published: &[Published]) -> Option<(u16, u16)> {
    let single = reached_by_tcp(published).find(|entry| entry.more == 0);

    single
        .or_else(|| reached_by_tcp(published).next())
        .map(|entry| (entry.host, entry.container))
}

/// The pair by which the proxy finds the container's port `container`.
fn pair_to(published: &[Published], container: u16) -> Option<(u16, u16)> {
    reached_by_tcp(published).find_map(|entry| {
        let offset = container
            .checked_sub(entry.container)
            .filter(|offset| *offset <= entry.more)?;

        Some((entry.host.checked_add(offset)?, container))
    })
}

fn reached_by_tcp(published: &[Published]) -> impl Iterator<Item = &Published> {
    published.iter().filter(|entry| entry.is_reached() && !entry.udp)
}

/// Where a domain leads, once what was typed is held against the Compose file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServicePort {
    pub host: u16,
    /// `None` when neither the person nor the Compose file says.
    pub container: Option<u16>,
    /// What to add to the Compose file before the domain leads anywhere.
    pub missing: Option<String>,
}

/// One number means the pair the Compose file publishes on it, or both sides of a new pair. `Err`
/// says that the file publishes another pair on that port.
pub fn settle(
    (host, container): (u16, Option<u16>),
    published: Option<&[Published]>,
    protocol: Protocol,
) -> Result<ServicePort, String> {
    let Some(published) = published else {
        return Ok(ServicePort {
            host,
            container,
            missing: None,
        });
    };

    let (container, problem) = match (entry_for(published, host, protocol), container) {
        (Some((_, real)), Some(typed)) if real != typed => {
            return Err(format!("The Compose file publishes {host}:{real}."));
        }
        (Some((entry, real)), _) => {
            let elsewhere = entry.elsewhere.as_ref();
            (
                real,
                elsewhere.map(|address| format!("publishes {host} on {address} only, where the proxy can't reach it")),
            )
        }
        (None, typed) => (typed.unwrap_or(host), Some(format!("doesn't publish {host} yet"))),
    };
    let suffix = if protocol == Protocol::Udp { "/udp" } else { "" };

    Ok(ServicePort {
        host,
        container: Some(container),
        missing: problem.map(|problem| {
            format!("The Compose file {problem}. Add \"{host}:{container}{suffix}\" under ports and deploy.")
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_port_is_one_number_or_a_pair() {
        assert_eq!(parse_pair("8080"), Some((8080, None)));
        assert_eq!(parse_pair(" 8080:80 "), Some((8080, Some(80))));
        for wrong in [
            "",
            "0",
            "8080:0",
            "65536",
            "80:",
            ":80",
            "8080:80:80",
            "8080:80/udp",
            "web",
        ] {
            assert_eq!(parse_pair(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_pair_is_held_against_the_compose_file() {
        let published: Vec<Published> = [
            "8080:80",
            "10.213.7.2:3000:3000/tcp",
            "5353:53/udp",
            "9000-9002:7000-7002",
            "127.0.0.1:5432:5432",
            "10.213.7.2::81",
            "443",
        ]
        .iter()
        .filter_map(|mapping| Published::parse(mapping, Some(Ipv4Addr::new(10, 213, 7, 2))))
        .collect();
        let shown: Vec<String> = published.iter().map(ToString::to_string).collect();
        assert_eq!(
            shown,
            [
                "8080:80",
                "3000:3000",
                "5353:53/udp",
                "9000-9002:7000-7002",
                "127.0.0.1:5432:5432"
            ]
        );

        assert_eq!(first_web_port(&published[1..]), Some((3000, 3000)));
        assert_eq!(first_web_port(&published[2..]), Some((9000, 7000)), "a range at last");
        assert_eq!(first_web_port(&published[4..]), None);
        assert_eq!(pair_to(&published, 7002), Some((9002, 7002)));
        for unreached in [53, 5432, 7003] {
            assert_eq!(pair_to(&published, unreached), None);
        }

        let settled = |typed: &str, protocol| {
            settle(parse_pair(typed).unwrap(), Some(&published), protocol)
                .map(|port| (port.host, port.container.unwrap(), port.missing.is_some()))
        };
        let http = Protocol::Http;
        assert_eq!(settled("8080:80", http), Ok((8080, 80, false)));
        assert_eq!(settled("8080", http), Ok((8080, 80, false)), "the file's own pair");
        assert_eq!(settled("9001", http), Ok((9001, 7001, false)));
        assert_eq!(settled("5353", Protocol::Udp), Ok((5353, 53, false)));
        assert_eq!(settled("5353", http), Ok((5353, 5353, true)), "published for UDP only");
        assert_eq!(settled("5432", http), Ok((5432, 5432, true)), "loopback only");
        assert_eq!(settled("4000:80", http), Ok((4000, 80, true)));
        assert_eq!(
            settled("8080:3000", http),
            Err("The Compose file publishes 8080:80.".to_owned())
        );
        assert_eq!(
            settle((5353, None), Some(&[]), Protocol::Udp).unwrap().missing.unwrap(),
            "The Compose file doesn't publish 5353 yet. Add \"5353:5353/udp\" under ports and deploy."
        );
    }

    #[test]
    fn an_entry_counts_for_its_own_protocol_and_the_addresses_it_opens() {
        let settled = |ports: &str| {
            let yaml = format!("services: {{web: {{image: x, ports: [{ports}]}}}}");
            let stack = Stack::parse("x", &yaml, &Default::default()).unwrap();
            settle((9000, None), Some(&published_in(&stack, None)), Protocol::Http)
                .map(|port| (port.container.unwrap(), port.missing))
        };

        for other in ["'9000:53/UDP'", "'9000:53/sctp'", "'[::]:9000:90'"] {
            assert_eq!(settled(&format!("{other}, '9000:80/TCP'")), Ok((80, None)), "{other}");
        }
        assert_eq!(settled("'0.0.0.0:9000:80', '[::]:9000:80'"), Ok((80, None)));
        assert_eq!(
            settled("'[::]:9000:80'").unwrap().1.unwrap(),
            "The Compose file publishes 9000 on [::] only, where the proxy can't reach it. \
             Add \"9000:80\" under ports and deploy."
        );
    }

    #[test]
    fn a_compose_file_nobody_can_read_leaves_the_container_unknown() {
        let port = settle((8080, None), None, Protocol::Http).unwrap();

        assert_eq!((port.host, port.container, port.missing), (8080, None, None));
    }
}
