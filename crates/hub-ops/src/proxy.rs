//! The reverse proxy: one rootless Traefik per server, installed as a Podman Quadlet on the host
//! network so it can bind the public ports and reach every server's WireGuard address directly.
//!
//! Traefik is used because it issues and renews Let's Encrypt certificates on its own and reloads
//! routes from a watched directory, so the hub never has to schedule renewals or restarts for
//! HTTP routes. Raw TCP/UDP ports are static entry points: adding or removing one restarts it.

use std::collections::BTreeSet;
use std::net::Ipv4Addr;
use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::{Result, SshTarget, wireguard};

pub const SCRIPT: &str = include_str!("../scripts/proxy.sh");
pub const IMAGE: &str = "docker.io/library/traefik:v3.7";
pub const UNIT: &str = "rizzy-proxy";

/// Ports the proxy never hands to a raw route: SSH, the web entry points and WireGuard.
pub const RESERVED_PORTS: [u16; 4] = [22, 80, 443, wireguard::LISTEN_PORT];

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

/// One domain: `hostname` served on `public_port` (443 for HTTP), forwarded to `port` on the
/// WireGuard address of the server the service runs on.
#[derive(Debug, Clone)]
pub struct Route {
    pub id: u64,
    pub hostname: String,
    pub protocol: Protocol,
    pub upstream: Ipv4Addr,
    pub port: u16,
    pub public_port: u16,
}

#[derive(Debug, Clone, Default)]
pub struct Proxy {
    pub acme_email: Option<String>,
    pub routes: Vec<Route>,
}

impl Proxy {
    /// Writes the config, creates the unit on first use, opens the ports and (re)starts Traefik
    /// only when its entry points changed.
    pub async fn apply(&self, ssh: &SshTarget) -> Result<String> {
        let ports = self.open_ports(ssh).await?;
        let (static_config, dynamic) = (self.static_config(), self.dynamic_config());
        let args = [IMAGE, static_config.trim_end(), dynamic.trim_end()];
        let output = ssh.run_script_with(SCRIPT, &args, TIMEOUT).await?;

        Ok(format!("{ports}\n{}", output.trim()).trim().to_owned())
    }

    /// Stops and removes the unit. Certificates stay on the server for a later reinstall.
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
        let mut ports: BTreeSet<(Protocol, u16)> = [(Protocol::Tcp, 80), (Protocol::Tcp, 443)].into();
        ports.extend(
            self.routes
                .iter()
                .filter(|route| route.protocol != Protocol::Http)
                .map(|route| (route.protocol, route.public_port)),
        );

        ports
            .iter()
            .map(|(protocol, port)| format!("{} {port}\n", protocol.slug()))
            .collect()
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
            entry_points.insert(
                entry_point(route),
                json!({ "address": format!(":{}/{}", route.public_port, route.protocol.slug()) }),
            );
        }

        let mut acme = json!({
            "storage": "/etc/traefik/acme/acme.json",
            "httpChallenge": { "entryPoint": "web" },
        });
        if let Some(email) = &self.acme_email {
            acme["email"] = json!(email);
        }

        yaml(&json!({
            "entryPoints": entry_points,
            "providers": { "file": { "directory": "/etc/traefik/dynamic", "watch": true } },
            "certificatesResolvers": { RESOLVER: { "acme": acme } },
            "log": { "level": "INFO" },
            "global": { "checkNewVersion": false, "sendAnonymousUsage": false },
        }))
    }

    pub fn dynamic_config(&self) -> String {
        let mut config = Map::new();

        for route in &self.routes {
            let name = format!("domain-{}", route.id);
            let (section, router, service) = match route.protocol {
                Protocol::Http => (
                    "http",
                    json!({
                        "rule": format!("Host(`{}`)", route.hostname),
                        "entryPoints": ["websecure"],
                        "service": name,
                        "tls": { "certResolver": RESOLVER },
                    }),
                    json!({ "loadBalancer": { "servers": [{ "url": format!("http://{}:{}", route.upstream, route.port) }] } }),
                ),
                Protocol::Tcp => (
                    "tcp",
                    json!({ "rule": "HostSNI(`*`)", "entryPoints": [entry_point(route)], "service": name }),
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
        }

        yaml(&Value::Object(config))
    }

    async fn open_ports(&self, ssh: &SshTarget) -> Result<String> {
        let output = ssh
            .run_with_input(&["sudo", "-n", wireguard::HELPER, "ports"], &self.ports())
            .await?;

        Ok(output.trim().to_owned())
    }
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
                    upstream: Ipv4Addr::new(10, 213, 7, 2),
                    port: 8080,
                    public_port: 443,
                },
                Route {
                    id: 2,
                    hostname: "play.example.com".into(),
                    protocol: Protocol::Tcp,
                    upstream: Ipv4Addr::new(10, 213, 7, 3),
                    port: 25565,
                    public_port: 25565,
                },
            ],
        }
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
    }

    #[test]
    fn an_empty_proxy_still_serves_the_web_ports() {
        let empty = Proxy::default();

        assert_eq!(empty.ports(), "tcp 80\ntcp 443\n");
        assert_eq!(empty.dynamic_config().trim(), "{}");
        assert_eq!(proxy().ports(), "tcp 80\ntcp 443\ntcp 25565\n");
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
        assert!(helper_ports_check("").await);
        assert!(!helper_ports_check("tcp 80; id\n").await);
        assert!(!helper_ports_check("icmp 1\n").await);
        assert!(!helper_ports_check("tcp 70000\n").await);
        assert!(!helper_ports_check("tcp 0\n").await);
        assert!(!helper_ports_check("tcp 80 -j DROP\n").await);
    }
}
