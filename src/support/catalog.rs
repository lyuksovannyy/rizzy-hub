//! One-click installs of supporting services. An entry is a vetted Compose file plus the
//! variables it needs, installed as an ordinary service so deploys, domains, databases and
//! backups treat it like any other.

use std::collections::{BTreeMap, BTreeSet};

use laravel::model::update;
use laravel::str::random;
use serde::Serialize;

use crate::models::{Server, Service, ServiceDomain};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct App {
    pub key: &'static str,
    pub name: &'static str,
    pub summary: &'static str,
    /// Shown after the install: how to sign in the first time.
    pub first_login: &'static str,
    /// Part of the image name that marks a service as this app, however it was created.
    #[serde(skip)]
    pub image: &'static str,
    #[serde(skip)]
    pub compose: &'static str,
    /// The Compose service whose port the web UI and its domain use.
    #[serde(skip)]
    pub web: Port,
    /// More published ports, such as Git over SSH, each with the variable that holds it.
    #[serde(skip)]
    pub extra_ports: &'static [Port],
    /// Variables filled with a fresh random value at install.
    #[serde(skip)]
    pub secrets: &'static [&'static str],
    /// The Compose service running its database, adopted so backups dump it.
    #[serde(skip)]
    pub database: Option<&'static str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Port {
    pub variable: &'static str,
    pub default: u16,
}

/// The port Grafana's Loki takes the proxies' access logs on.
pub const LOKI_PORT: Port = Port {
    variable: "LOKI_PORT",
    default: 3100,
};

pub const APPS: [App; 3] = [
    App {
        key: "grafana",
        name: "Grafana",
        summary: "Dashboards and alerting, with every reverse proxy's access log in its Loki. Embedding is on, so shared panels can go on the startpage.",
        first_login: "Sign in as admin with ADMIN_PASSWORD from the service's environment.",
        image: "grafana/grafana",
        compose: include_str!("../../resources/catalog/grafana.yml"),
        web: Port {
            variable: "PORT",
            default: 3000,
        },
        extra_ports: &[LOKI_PORT],
        secrets: &["ADMIN_PASSWORD"],
        database: None,
    },
    App {
        key: "forgejo",
        name: "Forgejo",
        summary: "Git server with issues, pull requests and packages, on PostgreSQL.",
        first_login: "The hub makes its admin once a new install runs: sign in with ADMIN_USERNAME and ADMIN_PASSWORD from the service's environment. Registration is closed.",
        image: "forgejo/forgejo",
        compose: include_str!("../../resources/catalog/forgejo.yml"),
        web: Port {
            variable: "PORT",
            default: 3000,
        },
        extra_ports: &[Port {
            variable: "SSH_PORT",
            default: 2222,
        }],
        secrets: &["DB_PASSWORD", "SECRET_KEY"],
        database: Some("db"),
    },
    App {
        key: "authentik",
        name: "Authentik",
        summary: "Single sign-on and identity provider, on PostgreSQL.",
        first_login: "The Single sign-on page shows when its admin account is ready.",
        image: "goauthentik/server",
        compose: include_str!("../../resources/catalog/authentik.yml"),
        web: Port {
            variable: "PORT",
            default: 9000,
        },
        extra_ports: &[],
        secrets: &["DB_PASSWORD", "SECRET_KEY", "ADMIN_PASSWORD"],
        database: Some("db"),
    },
];

pub fn find(key: &str) -> Option<&'static App> {
    APPS.iter().find(|app| app.key == key)
}

/// Apps with a tab of their own. Authentik has the SSO page instead.
pub fn tabs() -> impl Iterator<Item = &'static App> {
    APPS.iter().filter(|app| app.key != "authentik")
}

/// The catalog app a service runs, told by its images so edited or hand-written installs count.
pub fn of(service: &Service) -> Option<&'static App> {
    let stack = service.stack().ok()?;
    APPS.iter()
        .find(|app| stack.services.iter().any(|compose| compose.image.contains(app.image)))
}

/// Where an installed app is reached: the address its ports bind to, the ports it got, and
/// the URL it should call itself by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    pub bind_ip: String,
    pub web_port: u16,
    pub extra_ports: Vec<u16>,
    pub url: String,
    /// The hub's own host, for apps that must be told where the hub is.
    pub hub_host: String,
}

impl App {
    /// The `.env` text of a fresh install. Secrets are new each time.
    pub fn env(&self, placement: &Placement) -> String {
        let mut lines = vec![
            format!("BIND_IP={}", placement.bind_ip),
            format!("{}={}", self.web.variable, placement.web_port),
        ];
        lines.extend(
            self.extra_ports
                .iter()
                .zip(&placement.extra_ports)
                .map(|(port, value)| format!("{}={value}", port.variable)),
        );
        lines.push(format!("ROOT_URL={}", placement.url));
        if self.compose.contains("${HUB_HOST}") {
            lines.push(format!("HUB_HOST={}", placement.hub_host));
        }
        lines.extend(self.secrets.iter().map(|name| format!("{name}={}", random(40))));

        lines.join("\n") + "\n"
    }
}

/// Picks the address and ports for an app on `server_id` (`None` = the hub's machine, whose
/// row, if it was added, is `machine`). Remote apps listen only on the server's WireGuard
/// address, which is where the proxy reaches them. So do apps on the hub's own machine once it
/// joined the network; until then they listen on every interface.
pub async fn place(
    app: &App,
    server_id: Option<u64>,
    machine: Option<&Server>,
    hostname: Option<&str>,
) -> laravel::Result<Option<Placement>> {
    let wireguard_ip = machine.and_then(Server::wireguard_ip);
    let (bind_ip, address) = match (server_id, wireguard_ip) {
        (Some(_), Some(ip)) => (ip.to_string(), ip.to_string()),
        (Some(_), None) => return Ok(None),
        (None, Some(ip)) => (ip.to_string(), ip.to_string()),
        (None, None) => ("0.0.0.0".to_owned(), hub_host()),
    };

    let mut taken = published_ports(server_id).await?;
    let mut claim = |wanted: u16| {
        let mut port = wanted;
        while taken.contains(&port) {
            port += 1;
        }
        taken.insert(port);
        port
    };
    let web_port = claim(app.web.default);
    let extra_ports = app.extra_ports.iter().map(|port| claim(port.default)).collect();

    let url = match hostname {
        Some(host) => format!("https://{host}/"),
        None => format!("http://{address}:{web_port}/"),
    };

    Ok(Some(Placement {
        bind_ip,
        web_port,
        extra_ports,
        url,
        hub_host: hub_host(),
    }))
}

/// The first port at or above `wanted` that no service on the machine publishes yet.
pub async fn free_port(server_id: Option<u64>, wanted: u16) -> laravel::Result<u16> {
    let taken = published_ports(server_id).await?;
    let mut port = wanted;
    while taken.contains(&port) {
        port += 1;
    }

    Ok(port)
}

/// Brings a catalog install in line before its deploy: one placed before its machine joined
/// WireGuard moves onto the WireGuard address, and its `ROOT_URL` follows its first public
/// domain, or else the address it listens on. A `ROOT_URL` someone set to another HTTPS
/// address is left alone. Returns a line for the deploy log when something changed.
pub async fn keep_current(service: &mut Service) -> laravel::Result<Option<String>> {
    let vars = service.variables();
    let (Some(app), Some(bind_ip)) = (of(service), vars.get("BIND_IP")) else {
        return Ok(None);
    };
    let mut changes = BTreeMap::new();

    let wireguard = super::proxies::upstream(service).await?;
    let bind_ip = match wireguard {
        Some(ip) if bind_ip == "0.0.0.0" => {
            changes.insert("BIND_IP", ip.to_string());
            ip.to_string()
        }
        _ => bind_ip.clone(),
    };

    let public = ServiceDomain::query()
        .filter(ServiceDomain::service_id.eq(service.id))
        .filter(ServiceDomain::scope.eq("public"))
        .filter(ServiceDomain::protocol.eq("http"))
        .order_by(ServiceDomain::id.asc())
        .first()
        .await?;
    let current = vars.get("ROOT_URL").map(String::as_str).unwrap_or_default();
    let root_url = match (public, vars.get(app.web.variable)) {
        (Some(domain), _) => Some(format!("https://{}/", domain.hostname)),
        (None, Some(port)) if !current.starts_with("https://") => {
            let host = if bind_ip == "0.0.0.0" { hub_host() } else { bind_ip };
            Some(format!("http://{host}:{port}/"))
        }
        _ => None,
    };
    if let Some(url) = root_url.filter(|url| url != current) {
        changes.insert("ROOT_URL", url);
    }

    let host = hub_host();
    if app.compose.contains("${HUB_HOST}") && vars.get("HUB_HOST") != Some(&host) {
        changes.insert("HUB_HOST", host);
    }

    if changes.is_empty() {
        return Ok(None);
    }
    // An install from before the catalog file used a variable gets the file that reads it.
    let reads_them = changes
        .keys()
        .all(|key| service.compose.contains(&format!("${{{key}}}")));
    let compose = if reads_them {
        service.compose.clone()
    } else {
        app.compose.to_owned()
    };
    let line = changes
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join(", ");
    let env = with_variables(service.env.as_deref().map(String::as_str).unwrap_or_default(), &changes);
    update!(service {
        compose,
        env: Some(env),
    })
    .await?;

    Ok(Some(format!("▸ Updated {line}")))
}

/// `env` with each of `variables` set: replaced where it was, appended where it wasn't.
pub fn with_variables(env: &str, variables: &BTreeMap<&str, String>) -> String {
    let mut out: String = env
        .lines()
        .filter(|line| {
            line.split_once('=')
                .is_none_or(|(key, _)| !variables.contains_key(key.trim()))
        })
        .map(|line| format!("{line}\n"))
        .collect();
    for (key, value) in variables {
        out.push_str(&format!("{key}={value}\n"));
    }
    out
}

/// The hub machine's address as browsers know it, from APP_URL, so a local app's link works
/// wherever the hub itself does.
fn hub_host() -> String {
    url::Url::parse(&laravel::config().app.url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_else(|| "localhost".to_owned())
}

/// Host ports the services already on a machine publish, read from their Compose files.
async fn published_ports(server_id: Option<u64>) -> laravel::Result<BTreeSet<u16>> {
    let query = Service::query();
    let services = match server_id {
        Some(id) => query.filter(Service::server_id.eq(id)).get().await?,
        None => query.filter(Service::server_id.is_null()).get().await?,
    };

    Ok(services
        .iter()
        .filter_map(|service| service.stack().ok())
        .flat_map(|stack| stack.services)
        .flat_map(|service| service.ports)
        .filter_map(|spec| host_port(&spec))
        .collect())
}

/// `8080` from `8080:80`, `10.0.0.1:8080:80` or `8080:80/udp`; `None` when only the
/// container port is given.
fn host_port(spec: &str) -> Option<u16> {
    let spec = spec.split('/').next()?;
    let parts: Vec<&str> = spec.rsplitn(3, ':').collect();
    match parts.as_slice() {
        [_, host] | [_, host, _] => host.split('-').next()?.parse().ok(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use hub_ops::{Engine, Stack};

    use super::*;
    use crate::models::parse_env;

    fn placement(extra: usize) -> Placement {
        Placement {
            bind_ip: "10.213.7.3".into(),
            web_port: 3001,
            extra_ports: vec![2222; extra],
            url: "https://git.example.com/".into(),
            hub_host: "hub.example.com".into(),
        }
    }

    #[test]
    fn every_entry_parses_cleanly_with_its_generated_env() {
        for app in &APPS {
            let env = parse_env(&app.env(&placement(app.extra_ports.len())));
            let stack = Stack::parse("check", app.compose, &env).unwrap_or_else(|e| panic!("{}: {e}", app.key));

            assert!(stack.warnings.is_empty(), "{}: {:?}", app.key, stack.warnings);
            assert!(!stack.backed_up_volumes().is_empty(), "{} keeps no data", app.key);
            for service in &stack.services {
                assert!(
                    !service.image.ends_with(":latest") && service.image.contains(':'),
                    "{} is not pinned",
                    service.image
                );
                for port in &service.ports {
                    assert!(port.starts_with("10.213.7.3:"), "{port} isn't bound to WireGuard");
                }
            }
            if let Some(database) = app.database {
                let db = stack
                    .services
                    .iter()
                    .find(|s| s.name == database)
                    .expect("database service");
                assert_eq!(Engine::detect(&db.image), Some(Engine::Postgres));
            }
        }
    }

    #[test]
    fn secrets_are_fresh_per_install() {
        let app = find("authentik").unwrap();
        let first = parse_env(&app.env(&placement(0)));
        let second = parse_env(&app.env(&placement(0)));

        assert_eq!(first["SECRET_KEY"].len(), 40);
        assert_ne!(first["SECRET_KEY"], second["SECRET_KEY"]);
        assert_eq!(first["ROOT_URL"], "https://git.example.com/");
    }

    #[test]
    fn host_ports_are_read_from_every_spec_form() {
        assert_eq!(host_port("8080:80"), Some(8080));
        assert_eq!(host_port("10.0.0.1:8080:80/udp"), Some(8080));
        assert_eq!(host_port("9000-9001:9000-9001"), Some(9000));
        assert_eq!(host_port("80"), None);
    }
}
