//! The reverse proxy: one rootless Traefik per server, installed as a Podman Quadlet on the host
//! network so it can bind the public ports and reach every server's WireGuard address directly.
//!
//! Traefik is used because it issues and renews Let's Encrypt certificates on its own and reloads
//! routes from a watched directory, so the hub never has to schedule renewals or restarts for
//! HTTP routes. Raw TCP/UDP ports are static entry points: adding or removing one restarts it.
//!
//! Next to it a proxy can run CoreDNS, which answers for the WireGuard-only and LAN names and
//! forwards everything else, so a router or a device can use it as its only resolver.
//!
//! When a Grafana from the catalog runs somewhere on the network, Traefik also sends its access
//! log over OTLP straight to that Grafana's Loki, so no log shipper runs next to it.

use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddrV4};
use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::{OpsError, Result, SshTarget, wireguard};

pub const SCRIPT: &str = include_str!("../scripts/proxy.sh");
pub const IMAGE: &str = "docker.io/library/traefik:v3.7";
pub const DNS_IMAGE: &str = "docker.io/coredns/coredns:1.15.0";
pub const UNIT: &str = "rizzy-proxy";

/// Ports the proxy never hands to a raw route: SSH, DNS, the web entry points and WireGuard.
pub const RESERVED_PORTS: [u16; 5] = [22, 53, 80, 443, wireguard::LISTEN_PORT];

/// Where LAN names may be reached from: private ranges, which include the WireGuard subnet.
const LAN_SOURCES: [&str; 5] = [
    "10.0.0.0/8",
    "172.16.0.0/12",
    "192.168.0.0/16",
    "127.0.0.0/8",
    "fc00::/7",
];

const TIMEOUT: Duration = Duration::from_secs(600);
const RESOLVER: &str = "letsencrypt";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Protocol {
    Http,
    Tcp,
    Udp,
}

impl Protocol {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "http" => Some(Self::Http),
            "tcp" => Some(Self::Tcp),
            "udp" => Some(Self::Udp),
            _ => None,
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Tcp => "tcp",
            Self::Udp => "udp",
        }
    }
}

/// Who can reach a name: anyone on the internet, devices on the home network, or only machines
/// in the WireGuard network. The last two get certificates from the hub's own authority.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Public,
    Lan,
    Internal,
}

impl Scope {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "public" => Some(Self::Public),
            "lan" => Some(Self::Lan),
            "internal" => Some(Self::Internal),
            _ => None,
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Lan => "lan",
            Self::Internal => "internal",
        }
    }
}

/// Where a route forwards to: an address, or a name the proxy's server resolves itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Upstream {
    Ip(IpAddr),
    Name(String),
}

impl Upstream {
    /// An IPv4 or IPv6 address (brackets optional), or a hostname such as `nas.lan` or
    /// `localhost`.
    pub fn parse(host: &str) -> Option<Self> {
        let host = host.trim().trim_end_matches('.');
        let bare = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host);
        if let Ok(ip) = bare.parse() {
            return Some(Self::Ip(ip));
        }
        let name = host.to_ascii_lowercase();
        let single_label = !name.contains('.') && is_valid_hostname(&format!("{name}.x"));
        (single_label || is_valid_hostname(&name)).then_some(Self::Name(name))
    }

    /// The host as stored: no brackets around IPv6.
    pub fn host(&self) -> String {
        match self {
            Self::Ip(ip) => ip.to_string(),
            Self::Name(name) => name.clone(),
        }
    }
}

impl From<Ipv4Addr> for Upstream {
    fn from(address: Ipv4Addr) -> Self {
        Self::Ip(address.into())
    }
}

impl std::fmt::Display for Upstream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ip(IpAddr::V6(ip)) => write!(f, "[{ip}]"),
            Self::Ip(IpAddr::V4(ip)) => write!(f, "{ip}"),
            Self::Name(name) => f.write_str(name),
        }
    }
}

/// Splits a route target such as `127.0.0.1:8443`, `[fd00::5]:8443`, `nas.lan:8080` or
/// `nas.lan` into where it goes and the port, when one was written.
pub fn parse_target(target: &str) -> Option<(Upstream, Option<u16>)> {
    let target = target.trim();
    let (host, port) = if let Some(rest) = target.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        match after {
            "" => (host, None),
            _ => (host, Some(after.strip_prefix(':')?)),
        }
    } else if target.matches(':').count() == 1 {
        let (host, port) = target.split_once(':')?;
        (host, Some(port))
    } else {
        (target, None)
    };
    let port = match port {
        Some(port) => Some(port.parse::<u16>().ok().filter(|p| *p > 0)?),
        None => None,
    };

    Some((Upstream::parse(host)?, port))
}

/// One domain: `hostname` served on `public_port` (443 for HTTP), forwarded to `port` on
/// `upstream`: the WireGuard address of the server a service runs on, or anything the
/// proxy's server reaches for something the hub doesn't run, such as 127.0.0.1.
#[derive(Debug, Clone)]
pub struct Route {
    pub id: u64,
    pub hostname: String,
    pub protocol: Protocol,
    pub scope: Scope,
    pub upstream: Upstream,
    pub port: u16,
    pub public_port: u16,
    /// Public HTTP routes only: serve the hub-issued certificate that covers the hostname
    /// instead of asking Let's Encrypt for one over HTTP.
    pub hub_certificate: bool,
    /// HTTP routes only: the upstream speaks HTTPS, usually with a self-signed certificate,
    /// so it isn't verified.
    pub upstream_https: bool,
    /// HTTP routes only: the sign-in in front of it.
    pub sign_in: Option<SignIn>,
}

/// What stands in front of a route that asks for a sign-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignIn {
    /// Authentik's outpost, which must let every request through first; its own paths on the
    /// hostname go straight to it.
    Outpost(SocketAddrV4),
    /// Nobody can be asked, so nobody gets in: every request is answered with 503.
    Unavailable,
}

/// A socket some program on the server listens on, as `ss` reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listener {
    pub protocol: Protocol,
    pub address: String,
    pub port: u16,
    /// Whether it's the proxy's own Traefik or CoreDNS, which may hold its ports already.
    pub ours: bool,
}

/// A port the proxy needs that another program already holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub protocol: Protocol,
    pub port: u16,
    pub address: String,
}

impl std::fmt::Display for Conflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} {} (held on {})",
            self.protocol.slug().to_uppercase(),
            self.port,
            self.address
        )
    }
}

/// A certificate and its key, PEM encoded, that Traefik serves to whichever hostname it covers.
#[derive(Debug, Clone)]
pub struct Certificate {
    pub cert_pem: String,
    pub key_pem: String,
}

/// The names the proxy's DNS server answers for itself; it forwards everything else.
#[derive(Debug, Clone, Default)]
pub struct Dns {
    pub hosts: Vec<(Ipv4Addr, String)>,
    pub upstreams: Vec<IpAddr>,
}

/// Where Traefik sends its access log: a Loki OTLP endpoint, and the name its lines carry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessLogs {
    pub endpoint: String,
    pub server: String,
}

#[derive(Debug, Clone, Default)]
pub struct Proxy {
    pub acme_email: Option<String>,
    pub routes: Vec<Route>,
    pub certificates: Vec<Certificate>,
    /// The proxy's own WireGuard address: WireGuard-only names are served there.
    pub wg_address: Option<Ipv4Addr>,
    /// The proxy's address on the home network: LAN names are served there.
    pub lan_address: Option<Ipv4Addr>,
    pub dns: Option<Dns>,
    pub access_logs: Option<AccessLogs>,
}

impl Proxy {
    /// Writes the config, creates the units on first use, opens the ports and (re)starts
    /// Traefik only when its entry points changed. Keys travel on stdin, never as arguments.
    pub async fn apply(&self, ssh: &SshTarget) -> Result<String> {
        let conflicts = self.conflicts(&listening(ssh).await?);
        if !conflicts.is_empty() {
            return Err(OpsError::Failed {
                program: "traefik".into(),
                stderr: conflicts_message(&conflicts),
            });
        }
        let ports = self.open_ports(ssh).await?;
        ssh.run_with_input(&["sh", "-c", CERTS_SCRIPT], &self.certificates_config())
            .await?;

        let (static_config, dynamic) = (self.static_config(), self.dynamic_config());
        let (dns_image, corefile, hosts) = match self.dns_files() {
            Some((corefile, hosts)) => (DNS_IMAGE, corefile, hosts),
            None => ("", String::new(), String::new()),
        };
        let args = [
            IMAGE,
            static_config.trim_end(),
            dynamic.trim_end(),
            dns_image,
            corefile.trim_end(),
            hosts.trim_end(),
        ];
        let output = ssh.run_script_with(SCRIPT, &args, TIMEOUT).await?;
        let pruned = self.prune_certificates(ssh).await?;

        Ok(format!("{ports}\n{}\n{pruned}", output.trim()).trim().to_owned())
    }

    /// Traefik serves a name's own Let's Encrypt certificate over a wildcard that covers it,
    /// keeps loading it from acme.json after its route moved to a hub certificate, and stops
    /// renewing it, so it would expire in place. Drops those and restarts Traefik to forget them.
    async fn prune_certificates(&self, ssh: &SshTarget) -> Result<String> {
        let stored = ssh.run_with_input(&["sh", "-c", ACME_READ_SCRIPT], "").await?;
        let Some(kept) = prune_acme(&stored, &self.resolver_hosts()) else {
            return Ok(String::new());
        };
        ssh.run_with_input(&["sh", "-c", ACME_WRITE_SCRIPT], &kept).await?;

        Ok("proxy: dropped Let's Encrypt certificates no route asks for".to_owned())
    }

    /// Hostnames whose certificate Traefik asks Let's Encrypt for itself.
    fn resolver_hosts(&self) -> BTreeSet<&str> {
        self.routes
            .iter()
            .filter(|r| r.protocol == Protocol::Http && r.scope == Scope::Public && !r.hub_certificate)
            .map(|r| r.hostname.as_str())
            .collect()
    }

    /// Stops and removes the units. Certificates stay on the server for a later reinstall.
    pub async fn remove(ssh: &SshTarget) -> Result<String> {
        let output = ssh.run_script_with(SCRIPT, &["--remove"], TIMEOUT).await?;
        let ports = ssh
            .run_with_input(&["sudo", "-n", wireguard::HELPER, "ports"], "")
            .await
            .unwrap_or_default();

        Ok(format!("{}\n{}", output.trim(), ports.trim()).trim().to_owned())
    }

    /// Every port the proxy listens on, as `rizzy-wg ports` reads them.
    pub fn ports(&self) -> String {
        let ports: BTreeSet<(Protocol, u16)> = self.binds().into_iter().map(|(p, port, _)| (p, port)).collect();

        ports
            .iter()
            .map(|(protocol, port)| format!("{} {port}\n", protocol.slug()))
            .collect()
    }

    /// Every socket Traefik and CoreDNS open: `None` is every address.
    pub fn binds(&self) -> Vec<(Protocol, u16, Option<Ipv4Addr>)> {
        let mut binds = vec![(Protocol::Tcp, 80, None), (Protocol::Tcp, 443, None)];
        if self.dns.is_some() {
            for ip in [self.wg_address, self.lan_address].into_iter().flatten() {
                binds.extend([(Protocol::Tcp, 53, Some(ip)), (Protocol::Udp, 53, Some(ip))]);
            }
        }
        binds.extend(
            self.routes
                .iter()
                .filter(|route| route.protocol != Protocol::Http)
                .map(|route| (route.protocol, route.public_port, self.bind_address(route))),
        );

        binds
    }

    /// The ports this config needs that some other program on the server already holds, such
    /// as a mail server's 25 or a web server still on 443. Binding them would fail, so the
    /// proxy leaves them alone and the person moves that program or picks another port.
    pub fn conflicts(&self, listeners: &[Listener]) -> Vec<Conflict> {
        let mut conflicts = Vec::new();
        for (protocol, port, bind) in self.binds() {
            for listener in listeners {
                if listener.ours || listener.protocol != protocol || listener.port != port {
                    continue;
                }
                let overlaps = match (bind, listener.address.parse::<IpAddr>()) {
                    (Some(ip), Ok(IpAddr::V4(held))) => held.is_unspecified() || held == ip,
                    (Some(_), Ok(IpAddr::V6(held))) => held.is_unspecified(),
                    (Some(_), Err(_)) => listener.address == "*",
                    (None, _) => true,
                };
                let conflict = Conflict {
                    protocol,
                    port,
                    address: listener.address.clone(),
                };
                if overlaps && !conflicts.contains(&conflict) {
                    conflicts.push(conflict);
                }
            }
        }

        conflicts
    }

    pub fn static_config(&self) -> String {
        let mut entry_points = Map::new();
        entry_points.insert(
            "web".into(),
            json!({
                "address": ":80",
                "http": { "redirections": { "entryPoint": { "to": "websecure", "scheme": "https" } } },
            }),
        );
        entry_points.insert("websecure".into(), json!({ "address": ":443" }));
        for route in self.routes.iter().filter(|r| r.protocol != Protocol::Http) {
            let host = self.bind_address(route).map(|ip| ip.to_string()).unwrap_or_default();
            entry_points.insert(
                entry_point(route),
                json!({ "address": format!("{host}:{}/{}", route.public_port, route.protocol.slug()) }),
            );
        }

        let mut acme = json!({
            "storage": "/etc/traefik/acme/acme.json",
            "httpChallenge": { "entryPoint": "web" },
        });
        if let Some(email) = &self.acme_email {
            acme["email"] = json!(email);
        }

        let mut config = json!({
            "entryPoints": entry_points,
            "providers": { "file": { "directory": "/etc/traefik/dynamic", "watch": true } },
            "certificatesResolvers": { RESOLVER: { "acme": acme } },
            "log": { "level": "INFO" },
            "global": { "checkNewVersion": false, "sendAnonymousUsage": false },
        });
        if let Some(logs) = &self.access_logs {
            // Loki indexes service.name, service.namespace and service.instance.id as labels,
            // so every proxy's lines are one `{service_namespace="rizzy-proxy"}` away.
            config["experimental"] = json!({ "otlpLogs": true });
            config["accessLog"] = json!({
                "otlp": {
                    "serviceName": "traefik",
                    "resourceAttributes": {
                        "service.namespace": "rizzy-proxy",
                        "service.instance.id": logs.server,
                        "host.name": logs.server,
                    },
                    "http": { "endpoint": logs.endpoint },
                },
            });
        }

        yaml(&config)
    }

    pub fn dynamic_config(&self) -> String {
        let mut config = Map::new();

        for route in &self.routes {
            let name = format!("domain-{}", route.id);
            let (section, router, service) = match route.protocol {
                Protocol::Http => (
                    "http",
                    json!({
                        "rule": http_rule(route),
                        "entryPoints": ["websecure"],
                        "service": name,
                        "tls": if route.scope == Scope::Public && !route.hub_certificate {
                            json!({ "certResolver": RESOLVER })
                        } else {
                            json!({})
                        },
                    }),
                    http_service(route),
                ),
                Protocol::Tcp => (
                    "tcp",
                    json!({ "rule": tcp_rule(route), "entryPoints": [entry_point(route)], "service": name }),
                    json!({ "loadBalancer": { "servers": [{ "address": format!("{}:{}", route.upstream, route.port) }] } }),
                ),
                Protocol::Udp => (
                    "udp",
                    json!({ "entryPoints": [entry_point(route)], "service": name }),
                    json!({ "loadBalancer": { "servers": [{ "address": format!("{}:{}", route.upstream, route.port) }] } }),
                ),
            };

            let section = config
                .entry(section)
                .or_insert_with(|| json!({ "routers": {}, "services": {} }));
            section["routers"][&name] = router;
            section["services"][&name] = service;

            match (route.protocol, route.sign_in) {
                (Protocol::Http, Some(SignIn::Outpost(outpost))) => add_sign_in(section, &name, route, outpost),
                // Traefik answers 503 for a service without servers, and the app's address
                // isn't in the file at all...
                (Protocol::Http, Some(SignIn::Unavailable)) => {
                    section["services"][&name] = json!({ "loadBalancer": { "servers": [] } });
                }
                _ => {}
            }
        }

        if self
            .routes
            .iter()
            .any(|r| r.protocol == Protocol::Http && r.upstream_https)
        {
            let http = config
                .entry("http")
                .or_insert_with(|| json!({ "routers": {}, "services": {} }));
            http["serversTransports"] = json!({ UNVERIFIED: { "insecureSkipVerify": true } });
        }

        yaml(&Value::Object(config))
    }

    /// The certificates Traefik serves by SNI, inline, in a file of their own.
    pub fn certificates_config(&self) -> String {
        if self.certificates.is_empty() {
            return yaml(&json!({}));
        }
        let certificates: Vec<Value> = self
            .certificates
            .iter()
            .map(|c| json!({ "certFile": c.cert_pem, "keyFile": c.key_pem }))
            .collect();

        yaml(&json!({ "tls": { "certificates": certificates } }))
    }

    /// CoreDNS's Corefile and hosts file. It listens on the proxy's WireGuard and LAN addresses
    /// only, so a proxy on a public server never becomes an open resolver. `.internal` names and
    /// their reverse lookups are refused to anyone outside WireGuard, whichever address they ask
    /// on, and never forwarded upstream.
    pub fn dns_files(&self) -> Option<(String, String)> {
        let dns = self.dns.as_ref()?;
        let binds: Vec<String> = [self.wg_address, self.lan_address]
            .into_iter()
            .flatten()
            .map(|ip| ip.to_string())
            .collect();
        if binds.is_empty() {
            return None;
        }
        let upstreams: Vec<String> = dns.upstreams.iter().map(IpAddr::to_string).collect();
        let upstreams = if upstreams.is_empty() {
            "1.1.1.1 1.0.0.1".to_owned()
        } else {
            upstreams.join(" ")
        };

        let binds = binds.join(" ");
        let [a, b, c, _] = wireguard::SUBNET.octets();
        let corefile = format!(
            "internal {c}.{b}.{a}.in-addr.arpa {{\n    bind {binds}\n    acl {{\n        allow net {}/{}\n        block\n    }}\n    hosts /etc/coredns/zone/hosts {{\n        ttl 60\n        reload 5s\n    }}\n    errors\n}}\n\n. {{\n    bind {binds}\n    hosts /etc/coredns/zone/hosts {{\n        ttl 60\n        reload 5s\n        fallthrough\n    }}\n    forward . {upstreams}\n    cache 60\n    errors\n}}\n",
            wireguard::SUBNET,
            wireguard::PREFIX,
        );
        let hosts = dns.hosts.iter().map(|(ip, name)| format!("{ip} {name}\n")).collect();

        Some((corefile, hosts))
    }

    pub fn bind_address(&self, route: &Route) -> Option<Ipv4Addr> {
        match route.scope {
            Scope::Public => None,
            Scope::Lan => self.lan_address,
            Scope::Internal => self.wg_address,
        }
    }

    async fn open_ports(&self, ssh: &SshTarget) -> Result<String> {
        let output = ssh
            .run_with_input(&["sudo", "-n", wireguard::HELPER, "ports"], &self.ports())
            .await?;

        Ok(output.trim().to_owned())
    }
}

/// Writes stdin to the proxy's certificates file, readable by its owner only.
const ACME_READ_SCRIPT: &str = r#"cat "$HOME/.local/share/rizzy-hub/proxy/acme/acme.json" 2>/dev/null || true"#;

const ACME_WRITE_SCRIPT: &str = r#"set -eu
file="$HOME/.local/share/rizzy-hub/proxy/acme/acme.json"
umask 077
cat > "$file.new"
mv "$file.new" "$file"
systemctl --user restart rizzy-proxy.service"#;

/// Traefik's acme.json without the certificates for names outside `keep`, or `None` when
/// nothing changes (or it isn't JSON, which is left to Traefik).
fn prune_acme(stored: &str, keep: &BTreeSet<&str>) -> Option<String> {
    let mut acme: Value = serde_json::from_str(stored).ok()?;
    let mut changed = false;

    for resolver in acme.as_object_mut()?.values_mut() {
        let Some(certificates) = resolver.get_mut("Certificates").and_then(Value::as_array_mut) else {
            continue;
        };
        let before = certificates.len();
        certificates.retain(|c| c["domain"]["main"].as_str().is_some_and(|main| keep.contains(main)));
        changed |= certificates.len() != before;
    }

    changed.then(|| acme.to_string())
}

const CERTS_SCRIPT: &str = r#"set -eu
dir="$HOME/.local/share/rizzy-hub/proxy/dynamic"
umask 077
mkdir -p "$dir"
cat > "$dir/.certs.yml.new"
mv "$dir/.certs.yml.new" "$dir/certs.yml""#;

/// Local names answer only to clients on the network they belong to, so a public request that
/// names one in its Host header can't reach a private service through 443.
fn http_rule(route: &Route) -> String {
    let host = format!("Host(`{}`)", route.hostname);
    let sources: Vec<String> = match route.scope {
        Scope::Public => return host,
        Scope::Lan => LAN_SOURCES.iter().map(|s| format!("ClientIP(`{s}`)")).collect(),
        Scope::Internal => vec![format!("ClientIP(`{}/{}`)", wireguard::SUBNET, wireguard::PREFIX)],
    };

    format!("{host} && ({})", sources.join(" || "))
}

/// A WireGuard-only port is bound to the WireGuard address, but Linux accepts packets for any of
/// its addresses on any interface, so a LAN device routing that subnet through the server could
/// still reach it. Checking the source closes that.
fn tcp_rule(route: &Route) -> String {
    match route.scope {
        Scope::Internal => format!(
            "HostSNI(`*`) && ClientIP(`{}/{}`)",
            wireguard::SUBNET,
            wireguard::PREFIX
        ),
        _ => "HostSNI(`*`)".to_owned(),
    }
}

/// Authentik's forward auth in front of a route, as its Traefik guide sets it up: a middleware
/// asking the outpost about every request, and a higher-priority router sending the outpost's
/// own paths (sign-in callback, sign-out) to it.
fn add_sign_in(section: &mut Value, name: &str, route: &Route, outpost: SocketAddrV4) {
    let middleware = format!("{name}-sign-in");
    let outpost_name = format!("{name}-outpost");

    section["middlewares"][&middleware] = json!({
        "forwardAuth": {
            "address": format!("http://{outpost}/outpost.goauthentik.io/auth/traefik"),
            "trustForwardHeader": true,
            "authResponseHeaders": SIGN_IN_HEADERS,
        }
    });
    section["routers"][name]["middlewares"] = json!([middleware]);
    let mut router = section["routers"][name].clone();
    router["rule"] = json!(format!(
        "{} && PathPrefix(`/outpost.goauthentik.io/`)",
        http_rule(route)
    ));
    router["service"] = json!(outpost_name);
    router["priority"] = json!(OUTPOST_PRIORITY);
    router.as_object_mut().map(|r| r.remove("middlewares"));
    section["routers"][&outpost_name] = router;
    section["services"][&outpost_name] =
        json!({ "loadBalancer": { "servers": [{ "url": format!("http://{outpost}") }] } });
}

/// Above any rule Traefik derives from a plain Host rule's length.
const OUTPOST_PRIORITY: u32 = 100_000;

/// What the outpost tells the app about the signed-in person.
const SIGN_IN_HEADERS: [&str; 6] = [
    "X-authentik-username",
    "X-authentik-groups",
    "X-authentik-email",
    "X-authentik-name",
    "X-authentik-uid",
    "X-authentik-jwt",
];

/// For HTTPS upstreams: the transport that skips verifying their usually self-signed certificate.
const UNVERIFIED: &str = "unverified-upstream";

fn http_service(route: &Route) -> Value {
    let scheme = if route.upstream_https { "https" } else { "http" };
    let mut balancer = json!({ "servers": [{ "url": format!("{scheme}://{}:{}", route.upstream, route.port) }] });
    if route.upstream_https {
        balancer["serversTransport"] = json!(UNVERIFIED);
    }

    json!({ "loadBalancer": balancer })
}

/// The sockets listening on the server. Without `ss` nothing can be checked, so the result is
/// empty and a port clash shows up as Traefik failing to bind instead.
pub async fn listening(ssh: &SshTarget) -> Result<Vec<Listener>> {
    let output = ssh
        .run_script("command -v ss >/dev/null 2>&1 || exit 0\nss -Hlntup 2>/dev/null || ss -Hlntu")
        .await?;

    Ok(parse_listeners(&output))
}

/// Parses `ss -Hlntup` lines: `tcp LISTEN 0 4096 0.0.0.0:443 0.0.0.0:* users:(("traefik",..))`.
/// Sockets of other users show no process, so they're never taken for the proxy's own.
pub fn parse_listeners(output: &str) -> Vec<Listener> {
    output
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let protocol = Protocol::parse(fields.first()?)?;
            let local = fields.get(4)?;
            let (address, port) = local.rsplit_once(':')?;
            let address = address.trim_start_matches('[').trim_end_matches(']');
            let address = address.split('%').next().unwrap_or(address);
            let process = fields.get(6..).map(|rest| rest.join(" ")).unwrap_or_default();

            Some(Listener {
                protocol,
                address: address.to_owned(),
                port: port.parse().ok()?,
                ours: process.contains("\"traefik\"") || process.contains("\"coredns\""),
            })
        })
        .collect()
}

pub fn conflicts_message(conflicts: &[Conflict]) -> String {
    let list: Vec<String> = conflicts.iter().map(ToString::to_string).collect();

    format!(
        "another program on this server already uses {}. Move it to another port, or bind it to 127.0.0.1 and route a domain to it, then push again.",
        list.join(", ")
    )
}

fn entry_point(route: &Route) -> String {
    format!("{}-{}", route.protocol.slug(), route.public_port)
}

fn yaml(value: &Value) -> String {
    serde_norway::to_string(value).expect("JSON values always serialize to YAML")
}

/// A fully qualified DNS name, lowercase, no wildcard: it ends up inside a Traefik rule.
pub fn is_valid_hostname(hostname: &str) -> bool {
    let labels: Vec<&str> = hostname.split('.').collect();

    hostname.len() <= 253
        && labels.len() >= 2
        && labels.iter().all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        })
}

#[cfg(test)]
mod tests {
    use std::process::Stdio;

    use tokio::io::AsyncWriteExt;
    use tokio::process::Command;

    use super::*;

    fn proxy() -> Proxy {
        Proxy {
            acme_email: Some("me@example.com".into()),
            routes: vec![
                Route {
                    id: 1,
                    hostname: "web.example.com".into(),
                    protocol: Protocol::Http,
                    upstream: Ipv4Addr::new(10, 213, 7, 2).into(),
                    port: 8080,
                    public_port: 443,
                    scope: Scope::Public,
                    hub_certificate: false,
                    upstream_https: false,
                    sign_in: None,
                },
                Route {
                    id: 2,
                    hostname: "play.example.com".into(),
                    protocol: Protocol::Tcp,
                    upstream: Ipv4Addr::new(10, 213, 7, 3).into(),
                    port: 25565,
                    public_port: 25565,
                    scope: Scope::Public,
                    hub_certificate: false,
                    upstream_https: false,
                    sign_in: None,
                },
            ],
            ..Proxy::default()
        }
    }

    fn local_proxy() -> Proxy {
        let route = |id, hostname: &str, protocol, scope| Route {
            id,
            hostname: hostname.into(),
            protocol,
            scope,
            upstream: Ipv4Addr::new(10, 213, 7, 3).into(),
            port: 8080,
            public_port: if protocol == Protocol::Http { 443 } else { 2525 },
            hub_certificate: false,
            upstream_https: false,
            sign_in: None,
        };

        Proxy {
            routes: vec![
                route(1, "home-blog.internal", Protocol::Http, Scope::Internal),
                route(2, "mail.lan", Protocol::Http, Scope::Lan),
                route(3, "mail.lan", Protocol::Tcp, Scope::Lan),
                route(4, "shop.example.com", Protocol::Http, Scope::Public),
            ],
            certificates: vec![Certificate {
                cert_pem: "-----BEGIN CERTIFICATE-----".into(),
                key_pem: "-----BEGIN PRIVATE KEY-----".into(),
            }],
            wg_address: Some(Ipv4Addr::new(10, 213, 7, 1)),
            lan_address: Some(Ipv4Addr::new(192, 168, 1, 5)),
            dns: Some(Dns {
                hosts: vec![
                    (Ipv4Addr::new(10, 213, 7, 1), "home-blog.internal".into()),
                    (Ipv4Addr::new(192, 168, 1, 5), "mail.lan".into()),
                ],
                upstreams: vec![],
            }),
            ..Proxy::default()
        }
    }

    #[test]
    fn access_logs_go_to_loki_only_when_a_grafana_takes_them() {
        assert!(!proxy().static_config().contains("accessLog"));

        let mut proxy = proxy();
        proxy.access_logs = Some(AccessLogs {
            endpoint: "http://10.213.7.4:3100/otlp/v1/logs".into(),
            server: "vps-1".into(),
        });
        let config = proxy.static_config();

        assert!(config.contains("experimental:\n  otlpLogs: true"));
        assert!(config.contains("endpoint: http://10.213.7.4:3100/otlp/v1/logs"));
        assert!(config.contains("service.instance.id: vps-1"));
    }

    #[test]
    fn local_names_only_answer_their_own_network() {
        let proxy = local_proxy();
        let dynamic = proxy.dynamic_config();

        assert!(dynamic.contains("Host(`home-blog.internal`) && (ClientIP(`10.213.7.0/24`))"));
        assert!(dynamic.contains("Host(`mail.lan`) && (ClientIP(`10.0.0.0/8`) ||"));
        assert!(dynamic.contains("rule: Host(`shop.example.com`)\n"));
        assert_eq!(dynamic.matches("certResolver").count(), 1);
        assert!(proxy.static_config().contains("192.168.1.5:2525/tcp"));
        assert!(
            proxy
                .certificates_config()
                .contains("certFile: '-----BEGIN CERTIFICATE-----'")
        );
    }

    #[test]
    fn wireguard_only_raw_ports_check_the_source_too() {
        let mut proxy = local_proxy();
        let mut internal = proxy.routes[2].clone();
        internal.id = 5;
        internal.hostname = "home-blog.internal".into();
        internal.scope = Scope::Internal;
        internal.public_port = 3000;
        proxy.routes.push(internal);
        let dynamic = proxy.dynamic_config();

        assert!(proxy.static_config().contains("10.213.7.1:3000/tcp"));
        assert!(dynamic.contains("HostSNI(`*`) && ClientIP(`10.213.7.0/24`)"));
        assert_eq!(dynamic.matches("ClientIP(`10.213.7.0/24`)").count(), 2);
    }

    #[test]
    fn authentik_answers_for_a_guarded_route_before_the_app_does() {
        let mut proxy = proxy();
        proxy.routes[0].sign_in = Some(SignIn::Outpost(SocketAddrV4::new(Ipv4Addr::new(10, 213, 7, 4), 9000)));
        let config: Value = serde_norway::from_str(&proxy.dynamic_config()).unwrap();
        let http = &config["http"];

        assert_eq!(
            http["middlewares"]["domain-1-sign-in"]["forwardAuth"]["address"],
            "http://10.213.7.4:9000/outpost.goauthentik.io/auth/traefik"
        );
        assert_eq!(http["routers"]["domain-1"]["middlewares"][0], "domain-1-sign-in");
        let outpost = &http["routers"]["domain-1-outpost"];
        assert_eq!(
            outpost["rule"],
            "Host(`web.example.com`) && PathPrefix(`/outpost.goauthentik.io/`)"
        );
        assert!(outpost.get("middlewares").is_none());
        assert_eq!(outpost["tls"]["certResolver"], RESOLVER);
        assert_eq!(
            http["services"]["domain-1-outpost"]["loadBalancer"]["servers"][0]["url"],
            "http://10.213.7.4:9000"
        );
        assert!(config["tcp"]["middlewares"].is_null());
    }

    #[test]
    fn a_guarded_route_with_nobody_to_ask_reaches_nothing() {
        let mut proxy = proxy();
        proxy.routes[0].sign_in = Some(SignIn::Unavailable);
        let text = proxy.dynamic_config();
        let config: Value = serde_norway::from_str(&text).unwrap();
        let http = &config["http"];

        assert_eq!(http["routers"]["domain-1"]["rule"], "Host(`web.example.com`)");
        assert_eq!(http["routers"]["domain-1"]["service"], "domain-1");
        assert_eq!(http["services"]["domain-1"]["loadBalancer"]["servers"], json!([]));
        assert!(
            !text.contains("http://10.213.7.2:8080"),
            "the app's address is left out"
        );
        assert!(http["middlewares"].is_null());
    }

    #[test]
    fn the_dns_server_binds_private_addresses_and_forwards_the_rest() {
        let proxy = local_proxy();
        let (corefile, hosts) = proxy.dns_files().unwrap();

        assert!(corefile.contains("bind 10.213.7.1 192.168.1.5\n"));
        assert!(corefile.starts_with("internal 7.213.10.in-addr.arpa {"));
        assert!(corefile.contains("allow net 10.213.7.0/24\n        block\n"));
        assert!(corefile.contains("forward . 1.1.1.1 1.0.0.1\n"));
        assert!(corefile.contains("fallthrough"));
        assert_eq!(hosts, "10.213.7.1 home-blog.internal\n192.168.1.5 mail.lan\n");
        assert_eq!(proxy.ports(), "tcp 53\ntcp 80\ntcp 443\ntcp 2525\nudp 53\n");
        assert!(Proxy::default().dns_files().is_none());
    }

    #[test]
    fn http_routes_get_a_certificate_and_raw_routes_get_an_entry_point() {
        let proxy = proxy();
        let static_config = proxy.static_config();
        let dynamic = proxy.dynamic_config();

        assert!(static_config.contains("tcp-25565"));
        assert!(static_config.contains(":25565/tcp"));
        assert!(static_config.contains("me@example.com"));
        assert!(static_config.contains("httpChallenge"));
        assert!(static_config.contains("certificatesResolvers:\n  letsencrypt:"));
        assert!(dynamic.contains("Host(`web.example.com`)"));
        assert!(dynamic.contains("certResolver: letsencrypt"));
        assert!(dynamic.contains("http://10.213.7.2:8080"));
        assert!(dynamic.contains("10.213.7.3:25565"));
        assert!(!dynamic.contains("udp"));
        assert!(!dynamic.contains("ClientIP"));
    }

    #[test]
    fn an_empty_proxy_still_serves_the_web_ports() {
        let empty = Proxy::default();

        assert_eq!(empty.ports(), "tcp 80\ntcp 443\n");
        assert_eq!(empty.dynamic_config().trim(), "{}");
        assert_eq!(proxy().ports(), "tcp 80\ntcp 443\ntcp 25565\n");
    }

    #[test]
    fn route_targets_are_an_address_or_a_name_with_an_optional_port() {
        let ip = |s: &str| Upstream::Ip(s.parse().unwrap());
        let name = |s: &str| Upstream::Name(s.into());
        for (input, expected) in [
            ("127.0.0.1:8443", Some((ip("127.0.0.1"), Some(8443)))),
            ("192.168.1.9", Some((ip("192.168.1.9"), None))),
            ("[fd00::5]:8443", Some((ip("fd00::5"), Some(8443)))),
            ("fd00::5", Some((ip("fd00::5"), None))),
            ("NAS.lan", Some((name("nas.lan"), None))),
            ("localhost:3000", Some((name("localhost"), Some(3000)))),
            ("nas.lan:0", None),
            ("nas.lan:http", None),
            ("[fd00::5]8443", None),
            ("bad host:80", None),
            ("", None),
        ] {
            assert_eq!(parse_target(input), expected, "{input}");
        }
    }

    #[test]
    fn ipv6_and_named_upstreams_render_as_traefik_addresses() {
        let mut proxy = proxy();
        proxy.routes[0].upstream = Upstream::parse("fd00::5").unwrap();
        proxy.routes[1].upstream = Upstream::parse("nas.lan").unwrap();
        let dynamic = proxy.dynamic_config();

        assert!(dynamic.contains("http://[fd00::5]:8080"));
        assert!(dynamic.contains("nas.lan:25565"));
    }

    #[test]
    fn https_upstreams_are_reached_without_verifying_their_certificate() {
        let mut proxy = proxy();
        proxy.routes[0].upstream = Ipv4Addr::LOCALHOST.into();
        proxy.routes[0].upstream_https = true;
        let dynamic = proxy.dynamic_config();

        assert!(dynamic.contains("https://127.0.0.1:8080"));
        assert!(dynamic.contains("serversTransport: unverified-upstream"));
        assert!(dynamic.contains("insecureSkipVerify: true"));
        assert!(!self::proxy().dynamic_config().contains("insecureSkipVerify"));
    }

    #[test]
    fn ports_other_programs_hold_are_reported_not_taken() {
        let ss = "\
tcp   LISTEN 0 4096 0.0.0.0:25 0.0.0.0:*
tcp   LISTEN 0 4096 [::]:25 [::]:*
tcp   LISTEN 0 4096 *:443 *:* users:((\"traefik\",pid=812,fd=8))
tcp   LISTEN 0 4096 127.0.0.1:8080 0.0.0.0:*
udp   UNCONN 0 0 10.213.7.1%wg0:53 0.0.0.0:*
tcp   LISTEN 0 4096 [::1]:25565 [::]:*
";
        let listeners = parse_listeners(ss);
        assert_eq!(listeners.len(), 6);
        assert!(listeners[2].ours);
        assert_eq!(listeners[4].address, "10.213.7.1");

        assert_eq!(
            proxy().conflicts(&listeners),
            vec![Conflict {
                protocol: Protocol::Tcp,
                port: 25565,
                address: "::1".into()
            }]
        );

        let mut mail = proxy();
        mail.routes[1].public_port = 25;
        let conflicts = mail.conflicts(&listeners);
        assert_eq!(conflicts.len(), 2);
        assert!(conflicts_message(&conflicts).contains("TCP 25 (held on 0.0.0.0)"));

        let local = local_proxy();
        assert_eq!(local.conflicts(&listeners).len(), 1);
        assert_eq!(local.conflicts(&listeners)[0].port, 53);
    }

    #[test]
    fn hostnames_that_could_break_a_rule_are_refused() {
        assert!(is_valid_hostname("web.example.com"));
        assert!(is_valid_hostname("a-b.c1.example.co"));
        assert!(!is_valid_hostname("example"));
        assert!(!is_valid_hostname("*.example.com"));
        assert!(!is_valid_hostname("web.example.com`) || Host(`x"));
        assert!(!is_valid_hostname("Web.example.com"));
        assert!(!is_valid_hostname("-web.example.com"));
        assert!(!is_valid_hostname("web..example.com"));
    }

    async fn helper_ports_check(input: &str) -> bool {
        let mut child = Command::new("sh")
            .arg("-c")
            .arg(wireguard::helper_script())
            .arg("rizzy-wg")
            .arg("ports-check")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).await.unwrap();

        child.wait().await.unwrap().success()
    }

    #[tokio::test]
    async fn the_helper_only_opens_plain_port_lines() {
        assert!(helper_ports_check(&proxy().ports()).await);
        assert!(helper_ports_check("udp 19132\n").await);
        assert!(helper_ports_check("tcp 25\ntcp 80\n").await);
        assert!(helper_ports_check("").await);
        assert!(!helper_ports_check("tcp 80; id\n").await);
        assert!(!helper_ports_check("icmp 1\n").await);
        assert!(!helper_ports_check("tcp 70000\n").await);
        assert!(!helper_ports_check("tcp 0\n").await);
        assert!(!helper_ports_check("tcp 80 -j DROP\n").await);
    }

    #[test]
    fn certificates_for_names_now_on_a_wildcard_are_dropped_from_acme_json() {
        let stored = r#"{"letsencrypt":{"Account":{"Email":""},"Certificates":[
            {"domain":{"main":"mail.example.com"},"certificate":"a","key":"b","Store":"default"},
            {"domain":{"main":"blog.example.org"},"certificate":"c","key":"d","Store":"default"}]}}"#;

        let kept = prune_acme(stored, &BTreeSet::from(["blog.example.org"])).expect("changed");
        assert!(!kept.contains("mail.example.com"));
        assert!(kept.contains("blog.example.org"));
        assert!(kept.contains("Account"));

        assert_eq!(prune_acme(&kept, &BTreeSet::from(["blog.example.org"])), None);
        assert_eq!(prune_acme("", &BTreeSet::new()), None);
    }
}
