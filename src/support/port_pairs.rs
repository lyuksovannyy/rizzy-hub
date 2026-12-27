//! The port of a service's domain as a pair, like in a Compose file: the port on its machine, then
//! the one in the container behind it.

use hub_ops::Stack;
use hub_ops::proxy::Protocol;

use crate::models::Service;
use crate::support::databases;

/// Reads `8080:80`, or `8080` with nothing said about the container.
pub fn parse_pair(typed: &str) -> Option<(u16, Option<u16>)> {
    let port = |text: &str| text.trim().parse::<u16>().ok().filter(|port| *port > 0);

    match typed.split_once(':') {
        Some((host, container)) => Some((port(host)?, Some(port(container)?))),
        None => Some((port(typed)?, None)),
    }
}

/// Neighbouring ports a Compose file publishes on its machine, mostly just one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Published {
    host: u16,
    container: u16,
    /// How many follow the first one.
    more: u16,
    udp: bool,
}

impl Published {
    /// What `ports:` entries say, but for those only the machine itself reaches.
    fn parse(mapping: &str) -> Option<Self> {
        let (ports, protocol) = mapping.split_once('/').unwrap_or((mapping, "tcp"));
        let (container, host) = match ports.rsplitn(3, ':').collect::<Vec<_>>()[..] {
            [container, host] => (container, host),
            [container, host, ip] if !ip.starts_with("127.") && ip != "localhost" && ip != "[::1]" => (container, host),
            _ => return None,
        };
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
            udp: protocol == "udp",
        })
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
        let protocol = if self.udp { "/udp" } else { "" };

        write!(f, "{}:{}{protocol}", range(self.host), range(self.container))
    }
}

pub fn published_in(stack: &Stack) -> Vec<Published> {
    stack
        .services
        .iter()
        .flat_map(|service| &service.ports)
        .filter_map(|mapping| Published::parse(mapping))
        .collect()
}

/// What the saved Compose file of a service publishes. `None` when it can't be read.
pub async fn published_by(service: &Service) -> laravel::Result<Option<Vec<Published>>> {
    if service.compose.trim().is_empty() {
        return Ok(Some(Vec::new()));
    }

    Ok(databases::links(service)
        .await?
        .stack(service)
        .ok()
        .map(|stack| published_in(&stack)))
}

/// The container's port behind `port` on the machine.
pub fn container_behind(published: &[Published], port: i64, protocol: Protocol) -> Option<u16> {
    let port = u16::try_from(port).ok()?;

    published
        .iter()
        .filter(|entry| entry.udp == (protocol == Protocol::Udp))
        .find_map(|entry| entry.container_behind(port))
}

/// The first single TCP port, where a service most likely answers a browser.
pub fn first_web_port(published: &[Published]) -> Option<(u16, u16)> {
    published
        .iter()
        .find(|entry| !entry.udp && entry.more == 0)
        .map(|entry| (entry.host, entry.container))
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

    match (container_behind(published, i64::from(host), protocol), container) {
        (Some(real), Some(typed)) if real != typed => Err(format!("The Compose file publishes {host}:{real}.")),
        (Some(real), _) => Ok(ServicePort {
            host,
            container: Some(real),
            missing: None,
        }),
        (None, _) => {
            let container = container.unwrap_or(host);
            let suffix = if protocol == Protocol::Udp { "/udp" } else { "" };
            Ok(ServicePort {
                host,
                container: Some(container),
                missing: Some(format!(
                    "The Compose file doesn't publish {host} yet. Add \"{host}:{container}{suffix}\" under ports and deploy."
                )),
            })
        }
    }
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
        .filter_map(|mapping| Published::parse(mapping))
        .collect();
        let shown: Vec<String> = published.iter().map(ToString::to_string).collect();
        assert_eq!(shown, ["8080:80", "3000:3000", "5353:53/udp", "9000-9002:7000-7002"]);

        assert_eq!(first_web_port(&published[1..]), Some((3000, 3000)));
        assert_eq!(first_web_port(&published[2..]), None);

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
    fn a_compose_file_nobody_can_read_leaves_the_container_unknown() {
        let port = settle((8080, None), None, Protocol::Http).unwrap();

        assert_eq!((port.host, port.container, port.missing), (8080, None, None));
    }
}
