//! Which container answers as an outpost of Authentik: its own web server, which has one built in,
//! or the outpost image on another server. A proxy lets a request through when whatever listens at
//! the outpost's address says yes, so it matters that it is one of these: Authentik's worker runs
//! the same image as its web server, and most other apps answer any question with 200.

use std::net::{IpAddr, Ipv4Addr, SocketAddrV4};
use std::ops::RangeInclusive;

use serde_json::Value;

use crate::{Containers, Result, Stack, StackService};

/// The two containers that can be an outpost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Authentik's web server.
    Embedded,
    /// A container that does nothing else.
    Standalone,
}

impl Kind {
    /// Its Compose service, which its container is called after.
    pub fn compose_service(self) -> &'static str {
        match self {
            Self::Embedded => "server",
            Self::Standalone => "outpost",
        }
    }

    fn repository(self) -> &'static str {
        match self {
            Self::Embedded => "goauthentik/server",
            Self::Standalone => "goauthentik/proxy",
        }
    }

    /// The image's own entrypoint and what a deploy may put after it.
    fn starts(self, entrypoint: &[String], command: &[String]) -> bool {
        match self {
            Self::Embedded => entrypoint.last().is_some_and(|word| word == "ak") && self.is_command(command),
            Self::Standalone => entrypoint == ["/authentik", "proxy"] && self.is_command(command),
        }
    }

    fn is_command(self, command: &[String]) -> bool {
        match self {
            Self::Embedded => matches!(command, [only] if WEB_COMMANDS.contains(&only.as_str())),
            Self::Standalone => command.is_empty(),
        }
    }

    /// Its image from any registry, whatever its tag.
    fn is_image(self, image: &str) -> bool {
        split_image(image)
            .0
            .strip_suffix(self.repository())
            .is_some_and(|registry| registry.is_empty() || registry.ends_with('/'))
    }

    fn is(self, service: &StackService) -> bool {
        service.name == self.compose_service()
            && service.build.is_none()
            && service.entrypoint.is_none()
            && self.is_image(&service.image)
            && self.is_command(&service.command)
    }
}

/// The port both listen on inside their container.
const WEB_PORT: u16 = 9000;

/// The commands of Authentik's image that run the web server.
const WEB_COMMANDS: [&str; 2] = ["server", "allinone"];

/// The outpost image that belongs to the Authentik server `image`: from the same registry and of
/// the same version. `None` when the image doesn't say which version it is.
pub fn image_beside(image: &str) -> Option<String> {
    let (name, tag) = split_image(image);
    let registry = name.strip_suffix(Kind::Embedded.repository())?;

    (!image.contains('@')).then_some(())?;
    Some(format!("{registry}{}:{}", Kind::Standalone.repository(), tag?))
}

/// The version an image names.
pub fn version(image: &str) -> Option<&str> {
    split_image(image).1
}

/// Repository and tag.
fn split_image(image: &str) -> (&str, Option<&str>) {
    let name = image.split('@').next().unwrap_or_default();

    match name.rsplit_once(':') {
        Some((name, tag)) if !tag.contains('/') => (name, Some(tag)),
        _ => (name, None),
    }
}

/// Asks an outpost, from inside its container, about each hostname on stdin: `$1` is the path.
/// Neither image has `curl`, but both have Bash.
const ASK: &str = r#"while read -r host; do
    { exec 3<>/dev/tcp/127.0.0.1/9000; } 2>/dev/null || exit 0
    echo listening
    printf 'GET /outpost.goauthentik.io/%s HTTP/1.1\r\nHost: %s\r\nX-Forwarded-Host: %s\r\nX-Forwarded-Proto: https\r\nX-Forwarded-Method: GET\r\nX-Forwarded-Uri: /\r\nConnection: close\r\n\r\n' "$1" "$host" "$host" >&3
    status=
    IFS=' ' read -r -t 5 _ status _ <&3
    exec 3>&-
    echo "$status $host"
done"#;

/// The hostnames whose visitors the outpost in `container` sends to the sign-in. It learns of a
/// new one seconds after Authentik does, and refuses it until then.
pub async fn guarded(containers: &Containers, container: &str, hostnames: &[String]) -> Result<Vec<String>> {
    let asked: String = hostnames.iter().map(|hostname| format!("{hostname}\n")).collect();
    // The question a proxy asks about every request.
    let answers = ask(containers, container, "auth/traefik", &asked).await?;

    Ok(redirected(&answers))
}

/// Whether the outpost in `container` answers at all. A standalone one doesn't before it got its
/// configuration from Authentik.
pub async fn answers(containers: &Containers, container: &str) -> Result<bool> {
    let answer = ask(containers, container, "ping", "localhost\n").await?;

    Ok(is_well(&answer))
}

async fn ask(containers: &Containers, container: &str, path: &str, hostnames: &str) -> Result<String> {
    containers
        .exec_with_input(container, None, &["bash", "-c", ASK, "ask", path], hostnames)
        .await
}

fn is_well(answer: &str) -> bool {
    answer
        .lines()
        .filter_map(|line| line.split_once(' ')?.0.parse::<u16>().ok())
        .any(|status| status < 500)
}

/// Nobody is signed in when the hub asks, so only a redirect means that the outpost guards it.
fn redirected(answers: &str) -> Vec<String> {
    answers
        .lines()
        .filter_map(|line| line.strip_prefix("302 "))
        .map(str::to_owned)
        .collect()
}

/// Whether deploying `stack` leaves this kind of outpost, and nothing else, answering at
/// `address`. The ports are the ones the deploy publishes, `Stack::bind_ports_to` included.
pub fn is_served_by(kind: Kind, stack: &Stack, address: SocketAddrV4) -> bool {
    let mut claims = stack.services.iter().flat_map(|service| {
        service
            .ports
            .iter()
            .filter_map(|port| Mapping::parse(port))
            .filter(|mapping| mapping.covers(address))
            .map(move |mapping| (service, mapping))
    });

    match (claims.next(), claims.next()) {
        (Some((service, mapping)), None) => kind.is(service) && mapping.is_exactly(address.port(), WEB_PORT),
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

/// Where the container described by `inspect` answers at `machine`'s address, if it is this kind
/// of outpost and running. Podman and Docker describe it the same way.
pub fn address(kind: Kind, inspected: &Value, machine: Ipv4Addr) -> Option<SocketAddrV4> {
    // One that is stopped has its ports in its description, but anything may be listening on them.
    let running = inspected["State"]["Running"].as_bool() == Some(true);

    address_once_started(kind, inspected, machine).filter(|_| running)
}

/// `address`, whether it runs or not.
pub fn address_once_started(kind: Kind, inspected: &Value, machine: Ipv4Addr) -> Option<SocketAddrV4> {
    let config = &inspected["Config"];
    let words = |value: &Value| -> Vec<String> {
        match value {
            Value::Array(words) => words.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
            Value::String(line) => line.split_whitespace().map(str::to_owned).collect(),
            _ => Vec::new(),
        }
    };
    if !kind.is_image(config["Image"].as_str()?) || !kind.starts(&words(&config["Entrypoint"]), &words(&config["Cmd"]))
    {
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
            Kind::Embedded,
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
            assert!(!is_served_by(Kind::Embedded, &stack(&services), OUTPOST), "{services}");
        }
    }

    #[test]
    fn any_mapping_over_the_address_takes_it() {
        let web = |port: &str| stack(&format!("  web:\n    image: nginx\n    ports: ['{port}']\n"));
        for port in [
            "9000:80",
            "9000",
            "0.0.0.0:9000:80",
            "[::]:9000:80",
            "8990-9010:8990-9010",
        ] {
            assert!(is_taken_by(&web(port), OUTPOST), "{port}");
        }
        for port in ["127.0.0.1:9000:80", "9001:9000", "9000:80/udp"] {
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

        assert_eq!(
            address(Kind::Embedded, &inspected(image, "server", "10.213.7.2"), MACHINE),
            outpost
        );
        assert_eq!(
            address(Kind::Embedded, &inspected(image, "server", ""), MACHINE),
            outpost
        );
        assert_eq!(address(Kind::Embedded, &inspected(image, "worker", ""), MACHINE), None);
        assert_eq!(
            address(Kind::Embedded, &inspected(image, "server", "127.0.0.1"), MACHINE),
            None
        );
        assert_eq!(
            address(Kind::Embedded, &inspected("nginx:1.27", "server", ""), MACHINE),
            None
        );
        let mut other = inspected(image, "server", "");
        other["Config"]["Entrypoint"] = json!(["nginx"]);
        assert_eq!(address(Kind::Embedded, &other, MACHINE), None);
        let mut stopped = inspected(image, "server", "");
        stopped["State"]["Running"] = json!(false);
        assert_eq!(address(Kind::Embedded, &stopped, MACHINE), None);
        assert_eq!(address_once_started(Kind::Embedded, &stopped, MACHINE), outpost);
        assert!(is_taken_by_container(&stopped, SocketAddrV4::new(MACHINE, 9100)));
        assert!(!is_taken_by_container(&stopped, OUTPOST));
        let loopback = inspected("nginx:1.27", "nginx", "127.0.0.1");
        assert!(!is_taken_by_container(&loopback, SocketAddrV4::new(MACHINE, 9100)));
        assert_eq!(address(Kind::Embedded, &json!({}), MACHINE), None);
    }

    #[test]
    fn an_outpost_on_another_server_is_told_by_its_own_image() {
        let outpost = |rest: &str| {
            stack(&format!(
                "  outpost:\n    image: ghcr.io/goauthentik/proxy:2026.11.0\n    ports: ['9000:9000']\n{rest}"
            ))
        };
        assert!(is_served_by(Kind::Standalone, &outpost(""), OUTPOST));
        assert!(!is_served_by(Kind::Embedded, &outpost(""), OUTPOST));
        for change in ["    command: sh\n", "    entrypoint: [nginx]\n"] {
            assert!(!is_served_by(Kind::Standalone, &outpost(change), OUTPOST), "{change}");
        }

        let nginx = "  outpost:\n    image: docker.io/library/nginx:1.27\n    ports: ['9000:9000']\n";
        assert!(!is_served_by(Kind::Standalone, &stack(nginx), OUTPOST));

        // As Podman describes the real image's container.
        let mut inspected = json!({
            "State": { "Running": true },
            "Config": {
                "Image": "ghcr.io/goauthentik/proxy:2026.11.0",
                "Cmd": null,
                "Entrypoint": ["/authentik", "proxy"],
            },
            "HostConfig": { "PortBindings": { "9000/tcp": [{ "HostIp": "10.213.7.2", "HostPort": "9000" }] } },
        });
        assert_eq!(address(Kind::Standalone, &inspected, MACHINE), Some(OUTPOST));
        assert_eq!(address(Kind::Embedded, &inspected, MACHINE), None);
        inspected["Config"]["Image"] = json!("docker.io/library/nginx:1.27");
        assert_eq!(address(Kind::Standalone, &inspected, MACHINE), None);
    }

    #[test]
    fn the_outpost_image_follows_the_server_image() {
        for (server, proxy) in [
            (
                "ghcr.io/goauthentik/server:2026.11.0",
                Some("ghcr.io/goauthentik/proxy:2026.11.0"),
            ),
            (
                "mirror.lan:5000/goauthentik/server:2026.2",
                Some("mirror.lan:5000/goauthentik/proxy:2026.2"),
            ),
            ("ghcr.io/goauthentik/server", None),
            ("ghcr.io/goauthentik/server:2026.11.0@sha256:0123", None),
            ("docker.io/library/nginx:1.27", None),
        ] {
            assert_eq!(image_beside(server).as_deref(), proxy, "{server}");
        }
    }

    #[test]
    fn an_answer_without_a_status_is_none() {
        assert!(is_well("listening\n204 localhost\n"));
        for silent in ["", "listening\n localhost\n", "listening\n502 localhost\n"] {
            assert!(!is_well(silent), "{silent}");
        }
    }
}
