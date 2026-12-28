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

use crate::middleware::SIGN_IN_RANK;
pub use crate::middleware::{Flaw, Header, Login, Middleware, RedirectTo, is_access};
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
    /// HTTP routes only: what else is done with a request, in any order. Each goes by a key of its
    /// own that is safe in a file, never by the name a person gave it.
    pub middlewares: Vec<(String, Middleware)>,
    /// A rule about who gets in is lost, so nobody does.
    pub closed: bool,
}

impl Route {
    /// Whether every request is answered with 503: a rule about who gets in, or whoever answers for
    /// the sign-in, is missing.
    pub fn is_closed(&self) -> bool {
        self.protocol == Protocol::Http
            && (self.closed
                || self.sign_in == Some(SignIn::Unavailable)
                || self
                    .middlewares
                    .iter()
                    .any(|(_, middleware)| middleware.is_access() && middleware.check().is_err()))
    }

    /// What acts on its requests, in the order it does. Nothing on a closed one: nobody gets that far.
    fn chain(&self) -> Vec<&(String, Middleware)> {
        if self.protocol != Protocol::Http || self.is_closed() {
            return Vec::new();
        }
        let mut chain: Vec<_> = self
            .middlewares
            .iter()
            .filter(|(_, middleware)| middleware.check().is_ok())
            .collect();
        chain.sort_by_key(|(_, middleware)| middleware.rank());

        chain
    }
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

/// Where an entry point listens. Every address is a word of its own, so a route whose address is
/// missing can never end up there by accident.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bind {
    Everywhere,
    Address(Ipv4Addr),
}

impl Bind {
    /// Whether something bound here also answers on `address`.
    pub fn covers(self, address: Ipv4Addr) -> bool {
        match self {
            Self::Everywhere => true,
            Self::Address(own) => own == address,
        }
    }

    fn overlaps(self, listener: &Listener) -> bool {
        let Self::Address(ip) = self else {
            return true;
        };
        match listener.address.parse::<IpAddr>() {
            Ok(IpAddr::V4(held)) => held.is_unspecified() || held == ip,
            Ok(IpAddr::V6(held)) => held.is_unspecified(),
            Err(_) => listener.address == "*",
        }
    }
}

impl std::fmt::Display for Bind {
    /// As Traefik writes the host of an entry point: nothing for every address.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Everywhere => Ok(()),
            Self::Address(ip) => write!(f, "{ip}"),
        }
    }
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

/// The names the proxy's DNS server answers for itself; it forwards everything else. The address
/// it is asked on tells which network the asker is in, and so which addresses it can reach.
#[derive(Debug, Clone, Default)]
pub struct Dns {
    /// What machines in the WireGuard network get.
    pub wireguard: Vec<(Ipv4Addr, String)>,
    /// What devices on the home network get. A WireGuard-only name among them is left out.
    pub lan: Vec<(Ipv4Addr, String)>,
    pub upstreams: Vec<IpAddr>,
}

/// CoreDNS's files: its Corefile and the hosts file of each side.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DnsFiles {
    pub corefile: String,
    pub wireguard: String,
    pub lan: String,
}

/// A LAN name that another proxy serves, passed on to it unopened for a home network that proxy
/// isn't on. The certificate, the sign-in and everything else in front of it stay over there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relay {
    pub id: u64,
    pub hostname: String,
    pub protocol: Protocol,
    /// 443 for HTTP.
    pub public_port: u16,
    /// The WireGuard address of the proxy that serves it.
    pub to: Ipv4Addr,
}

/// What a push did.
#[derive(Debug, Clone, Default)]
pub struct Applied {
    pub output: String,
    /// `Proxy::off_wireguard` as the server has it now.
    pub off_wireguard: BTreeSet<u64>,
    /// The relays, by id, whose port another program holds there, so they were left out.
    pub dropped_relays: BTreeSet<u64>,
}

/// Whether one home network can have both addresses, going by the size home networks have. Two homes
/// may use the same ones, which only their owner knows.
pub fn on_same_network(one: Ipv4Addr, other: Ipv4Addr) -> bool {
    one.octets()[..3] == other.octets()[..3]
}

/// Whether the address is in the hub's WireGuard network, and so none of a home network.
pub fn is_wireguard(address: Ipv4Addr) -> bool {
    on_same_network(address, wireguard::SUBNET)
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
    /// Raw LAN routes, by id, whose port on the WireGuard address belongs to something else.
    /// They answer on the LAN address alone.
    pub off_wireguard: BTreeSet<u64>,
    /// What it passes on to other proxies for its own home network.
    pub relays: Vec<Relay>,
    /// The WireGuard addresses of the proxies that pass names on to this one. They say who is
    /// asking, and only they are believed.
    pub relayed_by: BTreeSet<Ipv4Addr>,
}

impl Proxy {
    /// Writes the config, creates the units on first use, opens the ports and (re)starts
    /// Traefik only when its entry points changed. Keys travel on stdin, never as arguments.
    pub async fn apply(&self, ssh: &SshTarget) -> Result<Applied> {
        let listeners = listening(ssh).await?;
        let mut config = self.clone();
        let notes = config.yield_to(&listeners);
        let output = config.apply_past(&listeners, ssh).await?;
        let kept: BTreeSet<u64> = config.relays.iter().map(|relay| relay.id).collect();

        Ok(Applied {
            output: format!("{notes}{output}"),
            off_wireguard: config.off_wireguard,
            dropped_relays: self
                .relays
                .iter()
                .map(|relay| relay.id)
                .filter(|id| !kept.contains(id))
                .collect(),
        })
    }

    async fn apply_past(&self, listeners: &[Listener], ssh: &SshTarget) -> Result<String> {
        let conflicts = self.conflicts(listeners);
        if !conflicts.is_empty() {
            return Err(OpsError::Failed {
                program: "traefik".into(),
                stderr: conflicts_message(&conflicts),
            });
        }
        let ports = self.open_ports(ssh).await?;
        ssh.run_with_input(&["sh", "-c", &private_file("certs.yml")], &self.certificates_config())
            .await?;
        // The script puts them in place together with the routes that name them.
        ssh.run_with_input(&["sh", "-c", &private_file(NEXT_SECRETS)], &self.secrets_config())
            .await?;

        let args = self.script_arguments();
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let output = ssh.run_script_with(SCRIPT, &args, TIMEOUT).await?;
        let pruned = self.prune_certificates(ssh).await?;

        Ok(format!("{ports}\n{}\n{pruned}", output.trim()).trim().to_owned())
    }

    /// What `SCRIPT` is given: the images and every file but the certificates and the secrets.
    pub fn script_arguments(&self) -> [String; 7] {
        let (dns_image, dns) = match self.dns_files() {
            Some(files) => (DNS_IMAGE, files),
            None => ("", DnsFiles::default()),
        };

        [
            IMAGE,
            &self.static_config(),
            &self.dynamic_config(),
            dns_image,
            &dns.corefile,
            &dns.wireguard,
            &dns.lan,
        ]
        .map(|argument| argument.trim_end().to_owned())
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

    /// Every socket Traefik and CoreDNS open.
    pub fn binds(&self) -> Vec<(Protocol, u16, Bind)> {
        let mut binds = vec![
            (Protocol::Tcp, 80, Bind::Everywhere),
            (Protocol::Tcp, 443, Bind::Everywhere),
        ];
        if self.dns.is_some() {
            for bind in [self.wg_address, self.lan_only_address()]
                .into_iter()
                .flatten()
                .map(Bind::Address)
            {
                binds.extend([(Protocol::Tcp, 53, bind), (Protocol::Udp, 53, bind)]);
            }
        }
        for route in self.raw_routes() {
            binds.extend(
                self.bind_addresses(route)
                    .into_iter()
                    .map(|bind| (route.protocol, route.public_port, bind)),
            );
        }
        if let Some(address) = self.lan_only_address() {
            binds.extend(
                self.raw_relays()
                    .map(|relay| (relay.protocol, relay.public_port, Bind::Address(address))),
            );
        }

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
                let conflict = Conflict {
                    protocol,
                    port,
                    address: listener.address.clone(),
                };
                if bind.overlaps(listener) && !conflicts.contains(&conflict) {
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
        let mut websecure = json!({ "address": ":443" });
        if !self.relayed_by.is_empty() {
            websecure["proxyProtocol"] = json!({ "trustedIPs": self.relayed_by });
        }
        entry_points.insert("websecure".into(), websecure);
        if let Some(address) = self.lan_only_address() {
            for relay in self.raw_relays() {
                entry_points.insert(
                    relay_entry_point(relay),
                    json!({ "address": format!("{address}:{}/{}", relay.public_port, relay.protocol.slug()) }),
                );
            }
        }
        for route in self.raw_routes() {
            for (name, bind) in self.entry_points(route) {
                entry_points.insert(
                    name,
                    json!({ "address": format!("{bind}:{}/{}", route.public_port, route.protocol.slug()) }),
                );
            }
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
            let entry_points: Vec<String> = self.entry_points(route).into_iter().map(|(name, _)| name).collect();
            if entry_points.is_empty() {
                continue;
            }
            let (section, router, service) = match route.protocol {
                Protocol::Http => (
                    "http",
                    json!({
                        "rule": http_rule(route),
                        "entryPoints": entry_points,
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
                    json!({ "rule": tcp_rule(route), "entryPoints": entry_points, "service": name }),
                    json!({ "loadBalancer": { "servers": [{ "address": format!("{}:{}", route.upstream, route.port) }] } }),
                ),
                Protocol::Udp => (
                    "udp",
                    json!({ "entryPoints": entry_points, "service": name }),
                    json!({ "loadBalancer": { "servers": [{ "address": format!("{}:{}", route.upstream, route.port) }] } }),
                ),
            };

            let section = config
                .entry(section)
                .or_insert_with(|| json!({ "routers": {}, "services": {} }));
            section["routers"][&name] = router;
            section["services"][&name] = service;

            if route.is_closed() {
                // Traefik answers 503 for a service without servers, and the app's address
                // isn't in the file at all...
                section["services"][&name] = json!({ "loadBalancer": { "servers": [] } });
            } else if route.protocol == Protocol::Http {
                add_middlewares(section, &name, route);
            }
        }

        if self.lan_only_address().is_some() {
            for relay in &self.relays {
                add_relay(&mut config, relay);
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

    /// The middlewares that hold a password or a key, in a file of their own that never stands in a
    /// process's arguments. Traefik reads all its files as one, so the routes can name them.
    pub fn secrets_config(&self) -> String {
        let mut middlewares = Map::new();
        for (key, middleware) in self.routes.iter().flat_map(Route::chain) {
            if middleware.is_secret() {
                middlewares.insert(middleware_name(key), middleware.traefik());
            }
        }
        if middlewares.is_empty() {
            return yaml(&json!({}));
        }

        yaml(&json!({ "http": { "middlewares": middlewares } }))
    }

    /// CoreDNS's files. It listens on the proxy's WireGuard and LAN addresses only, so a proxy on
    /// a public server never becomes an open resolver, and answers on each from a hosts file of
    /// its own. `.internal` names and their reverse lookups are refused to anyone outside
    /// WireGuard, whichever address they ask on, and never forwarded upstream.
    pub fn dns_files(&self) -> Option<DnsFiles> {
        let dns = self.dns.as_ref()?;
        let sides: Vec<(Ipv4Addr, &str)> = [
            self.wg_address.map(|ip| (ip, "hosts-wireguard")),
            self.lan_only_address().map(|ip| (ip, "hosts-lan")),
        ]
        .into_iter()
        .flatten()
        .collect();
        if sides.is_empty() {
            return None;
        }
        let upstreams: Vec<String> = dns.upstreams.iter().map(IpAddr::to_string).collect();
        let upstreams = if upstreams.is_empty() {
            "1.1.1.1 1.0.0.1".to_owned()
        } else {
            upstreams.join(" ")
        };

        let binds: Vec<String> = sides.iter().map(|(ip, _)| ip.to_string()).collect();
        let binds = binds.join(" ");
        let [a, b, c, _] = wireguard::SUBNET.octets();
        let mut corefile = format!(
            "internal {c}.{b}.{a}.in-addr.arpa {{\n    bind {binds}\n    acl {{\n        allow net {}/{}\n        block\n    }}\n    hosts /etc/coredns/zone/hosts-wireguard {{\n        ttl 60\n        reload 5s\n    }}\n    errors\n}}\n",
            wireguard::SUBNET,
            wireguard::PREFIX,
        );
        for (ip, file) in &sides {
            corefile.push_str(&format!(
                "\n. {{\n    bind {ip}\n    hosts /etc/coredns/zone/{file} {{\n        ttl 60\n        reload 5s\n        fallthrough\n    }}\n    forward . {upstreams}\n    cache 60\n    errors\n}}\n"
            ));
        }
        let hosts = |answers: &[(Ipv4Addr, String)], internal: bool| {
            answers
                .iter()
                .filter(|(_, name)| internal || !name.ends_with(".internal"))
                .map(|(ip, name)| format!("{ip} {name}\n"))
                .collect()
        };

        Some(DnsFiles {
            corefile,
            wireguard: hosts(&dns.wireguard, true),
            lan: hosts(&dns.lan, false),
        })
    }

    /// Where a raw route listens: a public one everywhere, a LAN one on the LAN and the WireGuard
    /// address, a WireGuard-only one on the latter. Nothing when none of them exists: such a route
    /// isn't served, because the only other choice would be every address.
    pub fn bind_addresses(&self, route: &Route) -> Vec<Bind> {
        let on_wireguard = || {
            self.wg_address
                .filter(|_| !self.off_wireguard.contains(&route.id) && !self.answers_itself(route))
        };
        let addresses = match route.scope {
            Scope::Public => return vec![Bind::Everywhere],
            Scope::Lan => [self.lan_only_address(), on_wireguard()],
            Scope::Internal => [self.wg_address, None],
        };

        addresses.into_iter().flatten().map(Bind::Address).collect()
    }

    /// The raw routes no address was found for, which are therefore not served.
    pub fn unserved(&self) -> Vec<&Route> {
        self.raw_routes()
            .filter(|route| self.bind_addresses(route).is_empty() && !self.answers_itself(route))
            .collect()
    }

    /// Leaves the port of a raw LAN route on the WireGuard address to somebody else. `false` when
    /// it isn't served on any other address then. Its DNS server stops answering the name on that
    /// side when nothing else of it is left there.
    pub fn keep_off_wireguard(&mut self, id: u64) -> bool {
        self.off_wireguard.insert(id);
        let route = self.routes.iter().find(|route| route.id == id);
        if let Some((hostname, dns)) = route.map(|route| &route.hostname).zip(self.dns.as_mut()) {
            let still_there = self
                .routes
                .iter()
                .any(|other| other.hostname == *hostname && !self.off_wireguard.contains(&other.id));
            if !still_there {
                dns.wireguard
                    .retain(|(answer, name)| Some(*answer) != self.wg_address || name != hostname);
            }
        }

        self.routes
            .iter()
            .filter(|route| route.id == id)
            .any(|route| route.scope == Scope::Lan && !self.bind_addresses(route).is_empty())
    }

    /// Leaves a raw LAN port on the WireGuard address to the program that holds it, so that it
    /// costs neither its LAN side nor the other routes. One line for each.
    pub fn yield_to(&mut self, listeners: &[Listener]) -> String {
        let relays = self.drop_relays_held_by(listeners);
        let held: Vec<(u64, String)> = self
            .raw_routes()
            .filter(|route| route.scope == Scope::Lan)
            .filter_map(|route| {
                let bind = self.wg_address.map(Bind::Address)?;
                let taken = listeners.iter().any(|listener| {
                    !listener.ours
                        && listener.protocol == route.protocol
                        && listener.port == route.public_port
                        && bind.overlaps(listener)
                });
                let label = format!(
                    "{} on {} port {}",
                    route.hostname,
                    route.protocol.slug().to_uppercase(),
                    route.public_port
                );
                (taken && self.bind_addresses(route).contains(&bind)).then_some((route.id, label))
            })
            .collect();

        let routes: String = held
            .into_iter()
            .map(|(id, label)| {
                let left = if self.keep_off_wireguard(id) {
                    "answers on the LAN only"
                } else {
                    "isn't served"
                };
                format!("! {label} {left}: another program holds that port on the WireGuard address\n")
            })
            .collect();

        relays + &routes
    }

    /// Gives up what is passed on through a port that another program holds. Its DNS server stops
    /// answering the name on this side when nothing else of it is left there.
    fn drop_relays_held_by(&mut self, listeners: &[Listener]) -> String {
        let Some(address) = self.lan_only_address() else {
            return String::new();
        };
        let is_held = |relay: &Relay| {
            relay.protocol != Protocol::Http
                && listeners.iter().any(|listener| {
                    !listener.ours
                        && listener.protocol == relay.protocol
                        && listener.port == relay.public_port
                        && Bind::Address(address).overlaps(listener)
                })
        };
        let (dropped, kept): (Vec<Relay>, Vec<Relay>) = self.relays.drain(..).partition(is_held);
        self.relays = kept;

        let mut notes = String::new();
        for relay in dropped {
            notes.push_str(&format!(
                "! {} on {} port {} isn't passed on to this network: another program holds that port\n",
                relay.hostname,
                relay.protocol.slug().to_uppercase(),
                relay.public_port
            ));
            let still_there = self.relays.iter().any(|other| other.hostname == relay.hostname)
                || self.routes.iter().any(|route| route.hostname == relay.hostname);
            if let Some(dns) = self.dns.as_mut().filter(|_| !still_there) {
                dns.lan
                    .retain(|(answer, name)| *answer != address || *name != relay.hostname);
            }
        }

        notes
    }

    fn raw_relays(&self) -> impl Iterator<Item = &Relay> {
        self.relays.iter().filter(|relay| relay.protocol != Protocol::Http)
    }

    /// A service beside the proxy that publishes the very port its name is asked on answers there
    /// itself. The proxy taking it would keep the service from starting.
    fn answers_itself(&self, route: &Route) -> bool {
        route.scope == Scope::Lan
            && route.port == route.public_port
            && self
                .wg_address
                .is_some_and(|address| route.upstream == Upstream::Ip(address.into()))
    }

    /// The LAN address, unless somebody entered the WireGuard one: that isn't on the LAN.
    fn lan_only_address(&self) -> Option<Ipv4Addr> {
        self.lan_address.filter(|address| Some(*address) != self.wg_address)
    }

    fn raw_routes(&self) -> impl Iterator<Item = &Route> {
        self.routes.iter().filter(|route| route.protocol != Protocol::Http)
    }

    /// The entry points a route is served on. Traefik takes one address for each, so the
    /// WireGuard side of a LAN port has one of its own.
    fn entry_points(&self, route: &Route) -> Vec<(String, Bind)> {
        if route.protocol == Protocol::Http {
            return vec![("websecure".into(), Bind::Everywhere)];
        }
        let name = format!("{}-{}", route.protocol.slug(), route.public_port);

        self.bind_addresses(route)
            .into_iter()
            .map(|bind| {
                let wireguard = route.scope == Scope::Lan && self.wg_address.map(Bind::Address) == Some(bind);
                let suffix = if wireguard { "-wireguard" } else { "" };
                (format!("{name}{suffix}"), bind)
            })
            .collect()
    }

    async fn open_ports(&self, ssh: &SshTarget) -> Result<String> {
        let output = ssh
            .run_with_input(&["sudo", "-n", wireguard::HELPER, "ports"], &self.ports())
            .await?;

        Ok(output.trim().to_owned())
    }
}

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

/// `secrets.yml` until `SCRIPT` takes it. Traefik reads no file that ends like this.
const NEXT_SECRETS: &str = ".secrets.yml.next";

/// Writes stdin to one of the files Traefik watches, readable by its owner only.
fn private_file(name: &str) -> String {
    format!(
        r#"set -eu
dir="$HOME/.local/share/rizzy-hub/proxy/dynamic"
umask 077
mkdir -p "$dir"
cat > "$dir/.{name}.new"
mv "$dir/.{name}.new" "$dir/{name}""#
    )
}

/// Local names answer only to clients on the network they belong to, so a public request that
/// names one in its Host header can't reach a private service through 443.
fn http_rule(route: &Route) -> String {
    let host = format!("Host(`{}`)", route.hostname);

    match allowed_sources(route.scope) {
        Some(sources) => format!("{host} && ({sources})"),
        None => host,
    }
}

fn allowed_sources(scope: Scope) -> Option<String> {
    let sources: Vec<String> = match scope {
        Scope::Public => return None,
        Scope::Lan => LAN_SOURCES.iter().map(|s| format!("ClientIP(`{s}`)")).collect(),
        Scope::Internal => vec![format!("ClientIP(`{}/{}`)", wireguard::SUBNET, wireguard::PREFIX)],
    };

    Some(sources.join(" || "))
}

/// A local port is bound to a private address, but Linux accepts packets for any of its addresses
/// on any interface, so somebody routing that subnet through the server could still reach it.
/// Checking the source closes that.
fn tcp_rule(route: &Route) -> String {
    match allowed_sources(route.scope) {
        Some(sources) => format!("HostSNI(`*`) && ({sources})"),
        None => "HostSNI(`*`)".to_owned(),
    }
}

/// A web name is told by its SNI and passed on with who is asking: the proxy that serves it would
/// otherwise take every device here for a machine inside WireGuard, and one that puts a
/// WireGuard-only name in its Host header would get through.
fn add_relay(config: &mut Map<String, Value>, relay: &Relay) {
    let name = format!("relay-{}", relay.id);
    let sources = allowed_sources(Scope::Lan).unwrap_or_default();
    let address = format!("{}:{}", relay.to, relay.public_port);
    let mut service = json!({ "loadBalancer": { "servers": [{ "address": address }] } });
    let (section, router) = match relay.protocol {
        Protocol::Http => {
            service["loadBalancer"]["serversTransport"] = json!(SAYS_WHO_ASKS);
            (
                "tcp",
                json!({
                    "rule": format!("HostSNI(`{}`) && ({sources})", relay.hostname),
                    "entryPoints": ["websecure"],
                    "service": name,
                    "tls": { "passthrough": true },
                }),
            )
        }
        Protocol::Tcp => (
            "tcp",
            json!({
                "rule": format!("HostSNI(`*`) && ({sources})"),
                "entryPoints": [relay_entry_point(relay)],
                "service": name,
            }),
        ),
        Protocol::Udp => (
            "udp",
            json!({ "entryPoints": [relay_entry_point(relay)], "service": name }),
        ),
    };

    let section = config
        .entry(section)
        .or_insert_with(|| json!({ "routers": {}, "services": {} }));
    section["routers"][&name] = router;
    section["services"][&name] = service;
    if relay.protocol == Protocol::Http {
        section["serversTransports"] = json!({ SAYS_WHO_ASKS: { "proxyProtocol": { "version": 2 } } });
    }
}

fn relay_entry_point(relay: &Relay) -> String {
    format!("relay-{}-{}", relay.protocol.slug(), relay.public_port)
}

/// The transport that puts the PROXY protocol's header in front of what is passed on.
const SAYS_WHO_ASKS: &str = "says-who-asks";

fn middleware_name(key: &str) -> String {
    format!("mw-{key}")
}

/// Puts a route's middlewares and its sign-in in front of it, in the one order there is.
fn add_middlewares(section: &mut Value, name: &str, route: &Route) {
    let chain = route.chain();
    for (key, middleware) in &chain {
        if !middleware.is_secret() {
            section["middlewares"][middleware_name(key)] = middleware.traefik();
        }
    }
    let (before, after) = chain.split_at(chain.partition_point(|(_, middleware)| middleware.rank() < SIGN_IN_RANK));
    let names = |of: &[&(String, Middleware)]| of.iter().map(|(key, _)| middleware_name(key)).collect::<Vec<_>>();

    let mut order = names(before);
    if let Some(SignIn::Outpost(outpost)) = route.sign_in {
        order.push(add_sign_in(section, name, route, outpost));
    }
    order.extend(names(after));
    if !order.is_empty() {
        section["routers"][name]["middlewares"] = json!(order);
    }
}

/// Authentik's forward auth in front of a route, as its Traefik guide sets it up: a middleware
/// asking the outpost about every request, whose name is returned, and a higher-priority router
/// sending the outpost's own paths (sign-in callback, sign-out) to it. Whoever may not reach the
/// route by address reaches those paths neither.
fn add_sign_in(section: &mut Value, name: &str, route: &Route, outpost: SocketAddrV4) -> String {
    let middleware = format!("{name}-sign-in");
    let outpost_name = format!("{name}-outpost");

    section["middlewares"][&middleware] = json!({
        "forwardAuth": {
            "address": format!("http://{outpost}/outpost.goauthentik.io/auth/traefik"),
            "trustForwardHeader": true,
            "authResponseHeaders": SIGN_IN_HEADERS,
        }
    });
    let mut router = section["routers"][name].clone();
    router["rule"] = json!(format!(
        "{} && PathPrefix(`/outpost.goauthentik.io/`)",
        http_rule(route)
    ));
    router["service"] = json!(outpost_name);
    router["priority"] = json!(OUTPOST_PRIORITY);
    let allowed: Vec<String> = route
        .chain()
        .into_iter()
        .filter(|(_, middleware)| matches!(middleware, Middleware::IpAllow { .. }))
        .map(|(key, _)| middleware_name(key))
        .collect();
    if !allowed.is_empty() {
        router["middlewares"] = json!(allowed);
    }
    section["routers"][&outpost_name] = router;
    section["services"][&outpost_name] =
        json!({ "loadBalancer": { "servers": [{ "url": format!("http://{outpost}") }] } });

    middleware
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
                    middlewares: vec![],
                    closed: false,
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
                    middlewares: vec![],
                    closed: false,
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
            middlewares: vec![],
            closed: false,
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
                wireguard: vec![
                    (Ipv4Addr::new(10, 213, 7, 1), "home-blog.internal".into()),
                    (Ipv4Addr::new(10, 213, 7, 1), "mail.lan".into()),
                ],
                lan: vec![
                    (Ipv4Addr::new(192, 168, 1, 5), "mail.lan".into()),
                    (Ipv4Addr::new(10, 213, 7, 1), "home-blog.internal".into()),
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
        let static_config = proxy.static_config();
        assert!(static_config.contains("tcp-2525:\n    address: 192.168.1.5:2525/tcp"));
        assert!(static_config.contains("tcp-2525-wireguard:\n    address: 10.213.7.1:2525/tcp"));
        let config: Value = serde_norway::from_str(&dynamic).unwrap();
        let raw = &config["tcp"]["routers"]["domain-3"];
        assert_eq!(raw["entryPoints"], json!(["tcp-2525", "tcp-2525-wireguard"]));
        assert!(
            raw["rule"]
                .as_str()
                .unwrap()
                .starts_with("HostSNI(`*`) && (ClientIP(`10.0.0.0/8`) ||")
        );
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
        assert!(dynamic.contains("HostSNI(`*`) && (ClientIP(`10.213.7.0/24`))"));
        assert_eq!(dynamic.matches("ClientIP(`10.213.7.0/24`)").count(), 2);
    }

    /// Over every scope, protocol, address, holder and target there is: only a public port may
    /// listen on every address, and what has no address of its own isn't in the files at all.
    #[test]
    fn a_local_port_never_listens_on_every_address() {
        let wg = Ipv4Addr::new(10, 213, 7, 1);
        let lan = Ipv4Addr::new(192, 168, 1, 5);
        let (mut seen, mut left_out) = (0, 0);
        for wg_address in [None, Some(wg)] {
            for lan_address in [None, Some(lan), Some(wg)] {
                for protocol in [Protocol::Tcp, Protocol::Udp] {
                    for scope in [Scope::Public, Scope::Lan, Scope::Internal] {
                        for upstream in [wg, Ipv4Addr::new(10, 213, 7, 3)] {
                            for held in [None, Some("10.213.7.1"), Some("0.0.0.0")] {
                                let mut proxy = proxy();
                                proxy.routes.truncate(1);
                                proxy.routes[0].protocol = protocol;
                                proxy.routes[0].scope = scope;
                                proxy.routes[0].upstream = upstream.into();
                                proxy.routes[0].public_port = 8080;
                                proxy.wg_address = wg_address;
                                proxy.lan_address = lan_address;
                                let listeners: Vec<Listener> = held
                                    .map(|address| Listener {
                                        protocol,
                                        address: address.into(),
                                        port: 8080,
                                        ours: false,
                                    })
                                    .into_iter()
                                    .collect();
                                proxy.yield_to(&listeners);

                                let binds = proxy.bind_addresses(&proxy.routes[0]);
                                let everywhere = binds.contains(&Bind::Everywhere);
                                assert_eq!(everywhere, scope == Scope::Public);
                                let text = proxy.static_config();
                                let config: Value = serde_norway::from_str(&text).unwrap();
                                let entry_points = config["entryPoints"].as_object().unwrap();
                                assert_eq!(entry_points.len(), 2 + binds.len());
                                for (name, entry) in entry_points {
                                    let address = entry["address"].as_str().unwrap();
                                    let web = ["web", "websecure"].contains(&name.as_str());
                                    assert!(web || everywhere || !address.starts_with(':'), "{text}");
                                }
                                let served = proxy.dynamic_config().contains("domain-1");
                                assert_eq!(served, !binds.is_empty());
                                seen += 1;
                                left_out += usize::from(!served);
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(seen, 216);
        assert!(left_out > 0);
    }

    #[test]
    fn a_lan_port_gives_way_on_wireguard_and_stays_on_the_lan() {
        let held = |address: &str| {
            vec![Listener {
                protocol: Protocol::Tcp,
                address: address.into(),
                port: 2525,
                ours: false,
            }]
        };

        let mut proxy = local_proxy();
        let note = proxy.yield_to(&held("10.213.7.1"));
        assert!(
            note.starts_with("! mail.lan on TCP port 2525 answers on the LAN only"),
            "{note}"
        );
        assert_eq!(proxy.conflicts(&held("10.213.7.1")), vec![]);
        assert!(proxy.static_config().contains("192.168.1.5:2525/tcp"));
        assert!(!proxy.static_config().contains("10.213.7.1:2525"));

        // On the LAN address itself it is refused, as ever...
        let mut proxy = local_proxy();
        assert_eq!(proxy.yield_to(&held("192.168.1.5")), "");
        assert_eq!(proxy.conflicts(&held("192.168.1.5")).len(), 1);

        // ...and without one there is nothing left to serve it on.
        proxy.lan_address = None;
        assert!(proxy.yield_to(&held("10.213.7.1")).contains("isn't served"));
        assert_eq!(proxy.conflicts(&held("10.213.7.1")), vec![]);
        assert_eq!(proxy.unserved().len(), 1);
        assert!(!proxy.dynamic_config().contains("domain-3"));
    }

    #[test]
    fn a_service_beside_the_proxy_keeps_its_own_port() {
        let mut proxy = local_proxy();
        proxy.routes[2].upstream = Ipv4Addr::new(10, 213, 7, 1).into();
        proxy.routes[2].port = 2525;

        assert!(!proxy.static_config().contains("10.213.7.1:2525"));
        assert!(proxy.static_config().contains("192.168.1.5:2525/tcp"));
        proxy.lan_address = None;
        assert!(proxy.bind_addresses(&proxy.routes[2]).is_empty());
        assert!(proxy.unserved().is_empty(), "the service answers there itself");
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

    fn login() -> Middleware {
        Middleware::BasicAuth {
            users: vec![Login {
                name: "egor".into(),
                hash: format!("$2b$08${}", "a".repeat(53)),
            }],
        }
    }

    fn allow(source: &str) -> Middleware {
        Middleware::IpAllow {
            sources: vec![source.into()],
        }
    }

    #[test]
    fn middlewares_stand_in_one_order_around_the_sign_in() {
        let mut proxy = proxy();
        let keyed = |key: &str, middleware| (key.to_owned(), middleware);
        proxy.routes[0].sign_in = Some(SignIn::Outpost(SocketAddrV4::new(Ipv4Addr::new(10, 213, 7, 4), 9000)));
        proxy.routes[0].middlewares = vec![
            keyed("compress", Middleware::Compress),
            keyed(
                "4",
                Middleware::StripPrefix {
                    paths: vec!["/api".into()],
                },
            ),
            keyed(
                "9",
                Middleware::RateLimit {
                    average: 5,
                    burst: 5,
                    period: 1,
                },
            ),
            keyed("security-headers", Middleware::SecurityHeaders),
            keyed("7", allow("192.168.1.0/24")),
        ];
        let config: Value = serde_norway::from_str(&proxy.dynamic_config()).unwrap();
        let http = &config["http"];

        assert_eq!(
            http["routers"]["domain-1"]["middlewares"],
            json!([
                "mw-7",
                "mw-9",
                "domain-1-sign-in",
                "mw-4",
                "mw-security-headers",
                "mw-compress"
            ])
        );
        assert_eq!(
            http["routers"]["domain-1-outpost"]["middlewares"],
            json!(["mw-7"]),
            "whoever may not get in reaches the sign-in neither"
        );
        assert_eq!(
            http["middlewares"]["mw-7"]["ipAllowList"]["sourceRange"][0],
            "192.168.1.0/24"
        );
        // A raw route has none, whatever it was given.
        proxy.routes[1].middlewares = vec![keyed("7", allow("192.168.1.0/24"))];
        let config: Value = serde_norway::from_str(&proxy.dynamic_config()).unwrap();
        assert!(config["tcp"]["middlewares"].is_null());
        assert!(config["tcp"]["routers"]["domain-2"]["middlewares"].is_null());
    }

    #[test]
    fn passwords_and_keys_stay_out_of_the_arguments() {
        let mut proxy = proxy();
        let key = Middleware::RequestHeaders {
            headers: vec![Header {
                name: "X-Api-Key".into(),
                value: "TOP-SECRET".into(),
            }],
        };
        proxy.routes[0].middlewares = vec![("3".into(), login()), ("5".into(), key)];
        let arguments = proxy.script_arguments().join("\n");
        let secrets: Value = serde_norway::from_str(&proxy.secrets_config()).unwrap();

        assert!(arguments.contains("mw-3") && arguments.contains("mw-5"));
        assert!(!arguments.contains("$2b$") && !arguments.contains("TOP-SECRET"));
        let defined = &secrets["http"]["middlewares"];
        assert!(
            defined["mw-3"]["basicAuth"]["users"][0]
                .as_str()
                .unwrap()
                .starts_with("egor:$2b$08$")
        );
        assert_eq!(
            defined["mw-5"]["headers"]["customRequestHeaders"]["X-Api-Key"],
            "TOP-SECRET"
        );
        assert_eq!(Proxy::default().secrets_config().trim(), "{}");
    }

    /// Runs `script` in `home` with stand-ins for what it calls.
    async fn run_in(home: &std::path::Path, script: &str, args: &[&str], input: &str) -> bool {
        let mut child = Command::new("sh")
            .args(["-c", script, "sh"])
            .args(args)
            .env("HOME", home)
            .env("PATH", format!("{}:/usr/bin:/bin", home.join("bin").display()))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).await.unwrap();

        child.wait().await.unwrap().success()
    }

    /// A route whose middleware is missing isn't served, so neither file may change without the other.
    #[tokio::test]
    async fn a_push_that_breaks_off_leaves_the_routes_with_their_secrets() {
        use std::os::unix::fs::PermissionsExt;

        let home = std::env::temp_dir().join(format!("rizzy-proxy-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(home.join("bin")).unwrap();
        for program in ["podman", "systemctl", "sleep"] {
            let file = home.join("bin").join(program);
            std::fs::write(&file, "#!/bin/sh\nexit 0\n").unwrap();
            std::fs::set_permissions(&file, PermissionsExt::from_mode(0o755)).unwrap();
        }
        let dynamic = home.join(".local/share/rizzy-hub/proxy/dynamic");
        let read = |file: &str| std::fs::read_to_string(dynamic.join(file)).unwrap_or_default();
        let stage = private_file(NEXT_SECRETS);

        assert!(run_in(&home, &stage, &[], "with mw-5").await);
        assert!(run_in(&home, SCRIPT, &["image", "static", "names mw-5"], "").await);
        assert_eq!(
            (read("routes.yml").trim(), &*read("secrets.yml")),
            ("names mw-5", "with mw-5")
        );

        // The connection drops here...
        assert!(run_in(&home, &stage, &[], "without").await);
        assert_eq!(
            (read("routes.yml").trim(), &*read("secrets.yml")),
            ("names mw-5", "with mw-5")
        );
        // ...and the next push starts afresh.
        assert!(run_in(&home, &stage, &[], "{}").await);
        assert!(run_in(&home, SCRIPT, &["image", "static", "names none"], "").await);
        assert_eq!((read("routes.yml").trim(), &*read("secrets.yml")), ("names none", "{}"));
        assert!(!dynamic.join(NEXT_SECRETS).exists());
        let mode = std::fs::metadata(dynamic.join("secrets.yml"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);

        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_route_whose_access_rule_is_lost_reaches_nothing() {
        let outpost = SignIn::Outpost(SocketAddrV4::new(Ipv4Addr::new(10, 213, 7, 4), 9000));
        for sign_in in [None, Some(outpost)] {
            for (closed, middlewares) in [
                (true, vec![]),
                (true, vec![("3".to_owned(), login())]),
                (false, vec![("3".to_owned(), allow("nonsense"))]),
                (false, vec![("3".to_owned(), Middleware::BasicAuth { users: vec![] })]),
            ] {
                let mut proxy = proxy();
                proxy.routes[0].sign_in = sign_in;
                proxy.routes[0].closed = closed;
                proxy.routes[0].middlewares = middlewares;
                let text = proxy.dynamic_config();
                let config: Value = serde_norway::from_str(&text).unwrap();

                assert_eq!(
                    config["http"]["services"]["domain-1"]["loadBalancer"]["servers"],
                    json!([])
                );
                assert!(!text.contains("10.213.7.2:8080") && !text.contains("mw-"), "{text}");
                assert_eq!(proxy.secrets_config().trim(), "{}");
            }
        }

        // Any other rule that can't be built is left out, and the site stays.
        let mut proxy = proxy();
        proxy.routes[0].middlewares = vec![("4".into(), Middleware::StripPrefix { paths: vec![] })];
        let text = proxy.dynamic_config();
        assert!(text.contains("10.213.7.2:8080") && !text.contains("mw-4"), "{text}");
    }

    #[test]
    fn the_dns_server_binds_private_addresses_and_forwards_the_rest() {
        let proxy = local_proxy();
        let files = proxy.dns_files().unwrap();
        let corefile = &files.corefile;

        assert!(corefile.starts_with("internal 7.213.10.in-addr.arpa {\n    bind 10.213.7.1 192.168.1.5\n"));
        assert!(corefile.contains("allow net 10.213.7.0/24\n        block\n"));
        assert_eq!(corefile.matches("forward . 1.1.1.1 1.0.0.1\n").count(), 2);
        assert_eq!(corefile.matches("fallthrough").count(), 2);
        for (address, file) in [("10.213.7.1", "hosts-wireguard"), ("192.168.1.5", "hosts-lan")] {
            let block = format!("\n. {{\n    bind {address}\n    hosts /etc/coredns/zone/{file} {{");
            assert_eq!(corefile.matches(&block).count(), 1, "{corefile}");
        }
        assert_eq!(files.wireguard, "10.213.7.1 home-blog.internal\n10.213.7.1 mail.lan\n");
        assert_eq!(files.lan, "192.168.1.5 mail.lan\n", "no .internal name on the LAN side");
        assert_eq!(proxy.ports(), "tcp 53\ntcp 80\ntcp 443\ntcp 2525\nudp 53\n");
        assert!(Proxy::default().dns_files().is_none());

        let mut vps = proxy.clone();
        vps.lan_address = None;
        let corefile = vps.dns_files().unwrap().corefile;
        assert_eq!(corefile.matches("\n. {").count(), 1);
        assert!(!corefile.contains("hosts-lan"));
        // The WireGuard address entered as the LAN one is still WireGuard, not a second side of it.
        vps.lan_address = vps.wg_address;
        assert_eq!(vps.dns_files().unwrap().corefile, corefile);
    }

    #[test]
    fn a_name_of_another_home_is_passed_on_unopened() {
        let relay = |id, hostname: &str, protocol, public_port| Relay {
            id,
            hostname: hostname.into(),
            protocol,
            public_port,
            to: Ipv4Addr::new(10, 213, 7, 9),
        };
        let mut proxy = local_proxy();
        proxy.relays = vec![
            relay(12, "films.lan", Protocol::Http, 443),
            relay(13, "play.lan", Protocol::Tcp, 25565),
            relay(14, "talk.lan", Protocol::Udp, 9987),
        ];
        let lan = Ipv4Addr::new(192, 168, 1, 5);
        for name in ["films.lan", "play.lan", "talk.lan"] {
            proxy.dns.as_mut().unwrap().lan.push((lan, name.into()));
        }
        let config: Value = serde_norway::from_str(&proxy.dynamic_config()).unwrap();
        let films = &config["tcp"]["routers"]["relay-12"];

        assert!(
            films["rule"]
                .as_str()
                .unwrap()
                .starts_with("HostSNI(`films.lan`) && (ClientIP(`10.0.0.0/8`) ||")
        );
        assert_eq!(films["tls"], json!({ "passthrough": true }));
        let balancer = &config["tcp"]["services"]["relay-12"]["loadBalancer"];
        assert_eq!(balancer["servers"][0]["address"], "10.213.7.9:443");
        assert_eq!(balancer["serversTransport"], SAYS_WHO_ASKS);
        assert_eq!(
            config["tcp"]["serversTransports"][SAYS_WHO_ASKS]["proxyProtocol"]["version"],
            2
        );
        assert!(config["http"]["routers"]["relay-12"].is_null(), "it isn't opened here");
        let static_config = proxy.static_config();
        assert!(static_config.contains("address: 192.168.1.5:25565/tcp"));
        assert!(static_config.contains("address: 192.168.1.5:9987/udp"));
        assert!(
            !static_config.contains("10.213.7.1:25565"),
            "only its own network needs it"
        );
        assert!(proxy.ports().contains("tcp 25565\n"));

        // One port that is taken costs that name and nothing else...
        let held = [Listener {
            protocol: Protocol::Tcp,
            address: "0.0.0.0".into(),
            port: 25565,
            ours: false,
        }];
        let notes = proxy.yield_to(&held);
        assert!(
            notes.contains("! play.lan on TCP port 25565 isn't passed on"),
            "{notes}"
        );
        assert_eq!(proxy.conflicts(&held), vec![]);
        assert_eq!(proxy.relays.len(), 2);
        let answers = proxy.dns_files().unwrap().lan;
        assert!(
            answers.contains("films.lan") && !answers.contains("play.lan"),
            "{answers}"
        );

        // ...and without a home network there is nobody to pass anything on for.
        proxy.lan_address = None;
        assert!(!proxy.dynamic_config().contains("relay-") && !proxy.static_config().contains("relay-"));
    }

    #[test]
    fn only_proxies_that_pass_names_on_may_say_who_asks() {
        let mut proxy = local_proxy();
        assert!(!proxy.static_config().contains("proxyProtocol"));

        proxy.relayed_by.insert(Ipv4Addr::new(10, 213, 7, 9));
        let config: Value = serde_norway::from_str(&proxy.static_config()).unwrap();
        assert_eq!(
            config["entryPoints"]["websecure"]["proxyProtocol"],
            json!({ "trustedIPs": ["10.213.7.9"] })
        );
        assert!(config["entryPoints"]["web"]["proxyProtocol"].is_null());
    }

    #[test]
    fn a_home_network_is_a_slash_24() {
        let ip = |text: &str| text.parse::<Ipv4Addr>().unwrap();

        assert!(on_same_network(ip("192.168.1.5"), ip("192.168.1.113")));
        assert!(!on_same_network(ip("192.168.1.5"), ip("192.168.2.5")));
        assert!(is_wireguard(ip("10.213.7.9")) && !is_wireguard(ip("10.213.8.9")));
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
