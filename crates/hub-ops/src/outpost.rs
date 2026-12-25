//! Which container answers for Authentik's embedded outpost. A proxy lets a request through when
//! whatever listens at the outpost's address says yes, so it matters that this is Authentik's
//! web server: its worker runs the same image, and most other apps answer any question with 200.

use std::net::{IpAddr, Ipv4Addr, SocketAddrV4};
use std::ops::RangeInclusive;

use serde_json::Value;

use crate::{Containers, Result, Stack, StackService};

/// The Compose service that is Authentik's web server, and the container the hub talks to it in.
pub const WEB_SERVICE: &str = "server";

/// The port the web server listens on inside its container.
const WEB_PORT: u16 = 9000;

/// The commands of Authentik's image that run the web server.
const WEB_COMMANDS: [&str; 2] = ["server", "allinone"];

/// Asks an outpost, from inside its container, about each hostname on stdin the way a proxy would.
/// Its image has no `curl`, but it has Bash.
const ASK: &str = r#"while read -r host; do
    { exec 3<>/dev/tcp/127.0.0.1/9000; } 2>/dev/null || exit 0
    echo listening
    printf 'GET /outpost.goauthentik.io/auth/traefik HTTP/1.1\r\nHost: %s\r\nX-Forwarded-Host: %s\r\nX-Forwarded-Proto: https\r\nX-Forwarded-Method: GET\r\nX-Forwarded-Uri: /\r\nConnection: close\r\n\r\n' "$host" "$host" >&3
    status=
    IFS=' ' read -r -t 5 _ status _ <&3
    exec 3>&-
    echo "$status $host"
done"#;

/// The hostnames whose visitors the outpost in `container` sends to the sign-in. It learns of a
/// new one seconds after Authentik does, and refuses it until then.
pub async fn guarded(containers: &Containers, container: &str, hostnames: &[String]) -> Result<Vec<String>> {
    let asked: String = hostnames.iter().map(|hostname| format!("{hostname}\n")).collect();
    let answers = containers
        .exec_with_input(container, None, &["bash", "-c", ASK], &asked)
        .await?;

    Ok(redirected(&answers))
}

/// Nobody is signed in when the hub asks, so only a redirect means that the outpost guards it.
fn redirected(answers: &str) -> Vec<String> {
    answers
        .lines()
        .filter_map(|line| line.strip_prefix("302 "))
        .map(str::to_owned)
        .collect()
}

/// Whether deploying `stack` leaves Authentik's web server, and nothing else, answering at
/// `address`. The ports are the ones the deploy publishes, `Stack::bind_ports_to` included.
pub fn is_served_by(stack: &Stack, address: SocketAddrV4) -> bool {
    let mut claims = stack.services.iter().flat_map(|service| {
        service
            .ports
            .iter()
            .filter_map(|port| Mapping::parse(port))
            .filter(|mapping| mapping.covers(address))
            .map(move |mapping| (service, mapping))
    });

    match (claims.next(), claims.next()) {
        (Some((service, mapping)), None) => is_web_server(service) && mapping.is_exactly(address.port(), WEB_PORT),
        _ => false,
    }
}

/// Whether deploying `stack` puts anything at `address`.
pub fn is_taken_by(stack: &Stack, address: SocketAddrV4) -> bool {
    stack
        .services
        .iter()
        .flat_map(|service| &service.ports)
        .filter_map(|port| Mapping::parse(port))
        .any(|mapping| mapping.covers(address))
}

fn is_web_server(service: &StackService) -> bool {
    service.name == WEB_SERVICE
        && service.build.is_none()
        && service.entrypoint.is_none()
        && is_authentik_image(&service.image)
        && is_web_command(&service.command)
}

/// Where the container described by `inspect` serves Authentik's outpost to `machine`'s
/// address, if it is Authentik's web server and running. Podman and Docker describe it the same
/// way.
pub fn address(inspected: &Value, machine: Ipv4Addr) -> Option<SocketAddrV4> {
    // One that is stopped has its ports in its description, but anything may be listening on them.
    let running = inspected["State"]["Running"].as_bool() == Some(true);

    address_once_started(inspected, machine).filter(|_| running)
}

/// `address`, whether it runs or not.
pub fn address_once_started(inspected: &Value, machine: Ipv4Addr) -> Option<SocketAddrV4> {
    let config = &inspected["Config"];
    let words = |value: &Value| -> Vec<String> {
        match value {
            Value::Array(words) => words.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
            Value::String(line) => line.split_whitespace().map(str::to_owned).collect(),
            _ => Vec::new(),
        }
    };
    let starts_authentik = words(&config["Entrypoint"]).last().is_some_and(|word| word == "ak");
    if !is_authentik_image(config["Image"].as_str()?) || !starts_authentik || !is_web_command(&words(&config["Cmd"])) {
        return None;
    }

    inspected["HostConfig"]["PortBindings"][format!("{WEB_PORT}/tcp")]
        .as_array()?
        .iter()
        .filter(|binding| listens_on(binding["HostIp"].as_str().unwrap_or_default(), machine))
        .find_map(|binding| binding["HostPort"].as_str()?.parse().ok())
        .filter(|port| *port != 0)
        .map(|port| SocketAddrV4::new(machine, port))
}

/// Whether the container described by `inspect` listens at `address` while it runs.
pub fn is_taken_by_container(inspected: &Value, address: SocketAddrV4) -> bool {
    inspected["HostConfig"]["PortBindings"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(port, _)| port.ends_with("/tcp"))
        .filter_map(|(_, bindings)| bindings.as_array())
        .flatten()
        .any(|binding| {
            binding["HostPort"].as_str() == Some(address.port().to_string().as_str())
                && listens_on(binding["HostIp"].as_str().unwrap_or_default(), *address.ip())
        })
}

fn is_web_command(command: &[String]) -> bool {
    matches!(command, [only] if WEB_COMMANDS.contains(&only.as_str()))
}

/// `goauthentik/server` from any registry, whatever its tag.
fn is_authentik_image(image: &str) -> bool {
    let name = image.split('@').next().unwrap_or_default();
    let name = match name.rsplit_once(':') {
        Some((name, tag)) if !tag.contains('/') => name,
        _ => name,
    };

    name == "goauthentik/server" || name.ends_with("/goauthentik/server")
}

/// One published TCP port or range of a Compose service.
struct Mapping {
    host_ip: String,
    host: RangeInclusive<u16>,
    container: RangeInclusive<u16>,
}

impl Mapping {
    /// `None` for UDP and for ports the engine picks the host side of.
    fn parse(spec: &str) -> Option<Self> {
        let (spec, protocol) = spec.split_once('/').unwrap_or((spec, "tcp"));
        if !protocol.eq_ignore_ascii_case("tcp") {
            return None;
        }
        let (rest, container) = spec.rsplit_once(':')?;
        let (host_ip, host) = rest.rsplit_once(':').unwrap_or(("", rest));

        Some(Self {
            host_ip: host_ip.trim_start_matches('[').trim_end_matches(']').to_owned(),
            host: range(host)?,
            container: range(container)?,
        })
    }

    fn covers(&self, address: SocketAddrV4) -> bool {
        self.host.contains(&address.port()) && listens_on(&self.host_ip, *address.ip())
    }

    fn is_exactly(&self, host: u16, container: u16) -> bool {
        self.host == (host..=host) && self.container == (container..=container)
    }
}

fn range(ports: &str) -> Option<RangeInclusive<u16>> {
    let (first, last) = ports.split_once('-').unwrap_or((ports, ports));

    Some(first.parse().ok()?..=last.parse().ok()?)
}

/// Whether a port published on `host_ip` is reached at the machine's own `address`.
fn listens_on(host_ip: &str, address: Ipv4Addr) -> bool {
    match host_ip.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => ip.is_unspecified() || ip == address,
        Ok(IpAddr::V6(ip)) => ip.is_unspecified(),
        Err(_) => host_ip.is_empty(),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::json;

    use super::*;

    const MACHINE: Ipv4Addr = Ipv4Addr::new(10, 213, 7, 2);
    const OUTPOST: SocketAddrV4 = SocketAddrV4::new(MACHINE, 9000);

    fn stack(services: &str) -> Stack {
        let mut stack = Stack::parse("ak", &format!("services:\n{services}"), &BTreeMap::new()).unwrap();
        stack.bind_ports_to(MACHINE);
        stack
    }

    fn server(rest: &str) -> String {
        format!("  server:\n    image: ghcr.io/goauthentik/server:2026.11.0\n{rest}")
    }

    #[test]
    fn only_a_redirect_to_the_sign_in_counts_as_guarded() {
        let answers = "listening\n302 a.example.com\nlistening\n404 b.example.com\nlistening\n200 c.example.com\nlistening\n d.example.com\n";

        assert_eq!(redirected(answers), ["a.example.com"]);
    }

    #[test]
    fn only_authentiks_own_web_server_serves_the_outpost() {
        let ports = "    ports: ['9000:9000']\n";
        assert!(is_served_by(
            &stack(&server(&format!("    command: server\n{ports}"))),
            OUTPOST
        ));

        let worker = "  worker:\n    image: ghcr.io/goauthentik/server:2026.11.0\n    command: worker\n";
        let refused = [
            server(ports),
            server(&format!("    command: worker\n{ports}")),
            server(&format!("    command: server\n    entrypoint: [nginx]\n{ports}")),
            server("    command: server\n    ports: ['9000:80']\n"),
            server("    command: server\n    ports: ['9001:9000']\n"),
            server("    command: server\n    ports: ['127.0.0.1:9000:9000']\n"),
            server("    command: server\n    ports: ['9000:9000/udp']\n"),
            // Another app where the web server was, next to a worker of the same image...
            format!("  server:\n    image: docker.io/library/nginx:1.27\n    command: server\n{ports}{worker}"),
            format!("  server:\n    image: example.com/goauthentik/server-fork:1\n    command: server\n{ports}"),
            // ...or beside one that only listens on loopback.
            format!(
                "{}  web:\n    image: docker.io/library/nginx:1.27\n    ports: ['8999-9001:8999-9001']\n",
                server("    command: server\n    ports: ['127.0.0.1:9000:9000']\n")
            ),
        ];
        for services in refused {
            assert!(!is_served_by(&stack(&services), OUTPOST), "{services}");
        }
    }

    #[test]
    fn any_mapping_over_the_address_takes_it() {
        let web = |port: &str| stack(&format!("  web:\n    image: nginx\n    ports: ['{port}']\n"));
        for port in ["9000:80", "0.0.0.0:9000:80", "[::]:9000:80", "8990-9010:8990-9010"] {
            assert!(is_taken_by(&web(port), OUTPOST), "{port}");
        }
        for port in ["127.0.0.1:9000:80", "9001:9000", "9000", "9000:80/udp"] {
            assert!(!is_taken_by(&web(port), OUTPOST), "{port}");
        }
    }

    #[test]
    fn a_running_container_says_where_it_serves_the_outpost() {
        let inspected = |image: &str, command: &str, host_ip: &str| {
            json!({
                "State": { "Running": true },
                "Config": { "Image": image, "Cmd": [command], "Entrypoint": ["dumb-init", "--", "ak"] },
                "HostConfig": { "PortBindings": { "9000/tcp": [{ "HostIp": host_ip, "HostPort": "9100" }] } },
            })
        };
        let image = "ghcr.io/goauthentik/server:2026.11.0";
        let outpost = Some(SocketAddrV4::new(MACHINE, 9100));

        assert_eq!(address(&inspected(image, "server", "10.213.7.2"), MACHINE), outpost);
        assert_eq!(address(&inspected(image, "server", ""), MACHINE), outpost);
        assert_eq!(address(&inspected(image, "worker", ""), MACHINE), None);
        assert_eq!(address(&inspected(image, "server", "127.0.0.1"), MACHINE), None);
        assert_eq!(address(&inspected("nginx:1.27", "server", ""), MACHINE), None);
        let mut other = inspected(image, "server", "");
        other["Config"]["Entrypoint"] = json!(["nginx"]);
        assert_eq!(address(&other, MACHINE), None);
        let mut stopped = inspected(image, "server", "");
        stopped["State"]["Running"] = json!(false);
        assert_eq!(address(&stopped, MACHINE), None);
        assert_eq!(address_once_started(&stopped, MACHINE), outpost);
        assert!(is_taken_by_container(&stopped, SocketAddrV4::new(MACHINE, 9100)));
        assert!(!is_taken_by_container(&stopped, OUTPOST));
        let loopback = inspected("nginx:1.27", "nginx", "127.0.0.1");
        assert!(!is_taken_by_container(&loopback, SocketAddrV4::new(MACHINE, 9100)));
        assert_eq!(address(&json!({}), MACHINE), None);
    }
}
