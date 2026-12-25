//! One-click installs of supporting services. An entry is a vetted Compose file plus the
//! variables it needs, installed as an ordinary service so deploys, domains, databases and
//! backups treat it like any other. Each entry says how many copies there may be and where
//! (`Topology`); whatever installs one asks `taken` and `unfit` first, and the unique
//! `app_installs.singleton_key` settles what two requests at once can't see of each other.

use std::collections::{BTreeMap, BTreeSet};

use laravel::model::update;
use laravel::str::random;
use serde::Serialize;

use crate::models::{AppInstall, InstallRole, Server, Service, ServiceDomain};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Development,
    Operations,
}

/// How many copies of an app there may be, and where.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Topology {
    /// One on the whole hub.
    Single,
    /// One on each server.
    PerServer,
    /// One core on the whole hub, and outposts on other servers that report to it.
    CoreWithOutposts,
}

/// How single sign-on works for an app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SignOn {
    /// It is what the others sign in through.
    Provider,
    /// It signs people in through Authentik itself.
    Oidc,
    /// It can't, but Authentik can stand guard in front of its domain.
    Guard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct App {
    pub key: &'static str,
    pub name: &'static str,
    pub summary: &'static str,
    /// Shown after the install: how to sign in the first time.
    pub first_login: &'static str,
    pub category: Category,
    pub topology: Topology,
    pub sign_on: SignOn,
    /// The page that manages it, for an app with one of its own.
    pub page: Option<&'static str>,
    /// Part of the image name that marks a service as this app, however it was created. An app
    /// on somebody else's image has none, and only the hub's own record tells it.
    #[serde(skip)]
    pub image: Option<&'static str>,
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

/// T3 Code runs on a plain Node image, so nothing marks its services but the hub's record of
/// them. `support::agents` installs it.
pub const T3_CODE: App = App {
    key: "t3code",
    name: "T3 Code",
    summary: "Coding agents (Claude Code, Codex, Pi and more) driven from the browser. Linked copies let one agent work on every server.",
    first_login: "Sign in to Claude or ChatGPT inside T3 Code with your own account.",
    category: Category::Development,
    topology: Topology::PerServer,
    sign_on: SignOn::Guard,
    page: Some("/ai"),
    image: None,
    compose: include_str!("../../resources/catalog/t3code.yml"),
    web: Port {
        variable: "PORT",
        default: 3773,
    },
    extra_ports: &[],
    secrets: &[],
    database: None,
};

pub const APPS: [App; 4] = [
    App {
        key: "forgejo",
        name: "Forgejo",
        summary: "Git server with issues, pull requests and packages, on PostgreSQL.",
        first_login: "The hub makes its admin once a new install runs: sign in with ADMIN_USERNAME and ADMIN_PASSWORD from the service's environment. Registration is closed.",
        category: Category::Development,
        topology: Topology::Single,
        sign_on: SignOn::Oidc,
        page: None,
        image: Some("forgejo/forgejo"),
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
    T3_CODE,
    App {
        key: "authentik",
        name: "Authentik",
        summary: "Single sign-on and identity provider, on PostgreSQL.",
        first_login: "The Single sign-on page shows when its admin account is ready.",
        category: Category::Operations,
        topology: Topology::CoreWithOutposts,
        sign_on: SignOn::Provider,
        page: Some("/sso"),
        image: Some("goauthentik/server"),
        compose: include_str!("../../resources/catalog/authentik.yml"),
        web: Port {
            variable: "PORT",
            default: 9000,
        },
        extra_ports: &[],
        secrets: &["DB_PASSWORD", "SECRET_KEY", "ADMIN_PASSWORD"],
        database: Some("db"),
    },
    App {
        key: "grafana",
        name: "Grafana",
        summary: "Dashboards and alerting, with every reverse proxy's access log in its Loki. Embedding is on, so shared panels can go on the startpage.",
        first_login: "Sign in as admin with ADMIN_PASSWORD from the service's environment.",
        category: Category::Operations,
        topology: Topology::Single,
        sign_on: SignOn::Oidc,
        page: None,
        image: Some("grafana/grafana"),
        compose: include_str!("../../resources/catalog/grafana.yml"),
        web: Port {
            variable: "PORT",
            default: 3000,
        },
        extra_ports: &[LOKI_PORT],
        secrets: &["ADMIN_PASSWORD"],
        database: None,
    },
];

pub fn find(key: &str) -> Option<&'static App> {
    APPS.iter().find(|app| app.key == key)
}

/// The catalog app a service runs, told by its images so edited or hand-written installs count.
pub fn of(service: &Service) -> Option<&'static App> {
    let stack = service.stack().ok()?;
    APPS.iter().find(|app| {
        app.image
            .is_some_and(|marker| stack.services.iter().any(|compose| compose.image.contains(marker)))
    })
}

/// A service running a catalog app, with the hub's record of it unless it was written by hand
/// or is a copy the hub doesn't manage.
#[derive(Debug, Clone)]
pub struct Installed {
    pub app: &'static App,
    pub service: Service,
    pub record: Option<AppInstall>,
}

impl Installed {
    pub fn role(&self) -> InstallRole {
        match (&self.record, self.app.topology) {
            (Some(record), _) => record.role,
            (None, Topology::CoreWithOutposts) => InstallRole::Core,
            (None, _) => InstallRole::Instance,
        }
    }
}

/// Every catalog app that runs somewhere, the hub's own installs before the ones it only found.
pub async fn installed() -> laravel::Result<Vec<Installed>> {
    let mut records: BTreeMap<u64, AppInstall> = AppInstall::query()
        .get()
        .await?
        .into_iter()
        .map(|record| (record.service_id, record))
        .collect();

    let mut found: Vec<Installed> = Service::query()
        .order_by(Service::id.asc())
        .get()
        .await?
        .into_iter()
        .filter_map(|service| {
            let record = records.remove(&service.id);
            // The record alone tells an app without a marker, and one whose Compose file can't be
            // read right now.
            let by_record = || {
                let app = find(&record.as_ref()?.app_key)?;
                (app.image.is_none() || service.stack().is_err()).then_some(app)
            };
            let app = of(&service).or_else(by_record)?;
            let record = record.filter(|record| record.app_key == app.key);
            Some(Installed { app, service, record })
        })
        .collect();
    found.sort_by_key(|install| install.record.is_none());

    Ok(found)
}

/// Why the hub takes no more copies of `app` anywhere, naming the machine the one it has runs on.
pub async fn taken(app: &App) -> laravel::Result<Option<String>> {
    if app.topology == Topology::PerServer {
        return Ok(None);
    }
    let holder = match installed()
        .await?
        .into_iter()
        .find(|install| install.app.key == app.key && install.role() != InstallRole::Outpost)
    {
        Some(install) => Some(install.service),
        None => holder(app).await?,
    };
    let Some(service) = holder else {
        return Ok(None);
    };
    let host = match Server::machine(service.server_id).await? {
        Some(server) => server.name,
        None => "the hub's own machine".to_owned(),
    };

    Ok(Some(format!(
        "{} already runs on {host}, and a hub takes only one. Remove the service {} first to move it.",
        app.name, service.name
    )))
}

/// The service that holds the app's singleton key though its Compose file no longer shows the
/// app. One that can't be read right now keeps the key; one that became something else gives it up.
async fn holder(app: &App) -> laravel::Result<Option<Service>> {
    let Some(record) = AppInstall::query()
        .filter(AppInstall::singleton_key.eq(app.key))
        .first()
        .await?
    else {
        return Ok(None);
    };
    let service = Service::find_or_fail(record.service_id).await?;
    if service.stack().is_err() {
        return Ok(Some(service));
    }
    record.delete().await?;

    Ok(None)
}

/// Why `app` can't go on a machine, whatever runs elsewhere. `None` is the hub's own machine
/// before it was added as a server.
pub fn unfit(app: &App, server: Option<&Server>) -> Option<String> {
    let Some(server) = server else {
        return (app.topology == Topology::PerServer)
            .then(|| "Add this machine on the Servers page and connect it to WireGuard first.".to_owned());
    };
    // The hub reaches its own machine without SSH, and there an app can listen on every interface...
    if server.local && app.topology != Topology::PerServer {
        return None;
    }
    if server.status == "unreachable" && !server.local {
        return Some(format!(
            "{} was unreachable when last checked. Check it again on its server page.",
            server.name
        ));
    }

    server.wireguard_ip().is_none().then(|| {
        format!(
            "{} isn't in the WireGuard network yet. Connect it on its server page first.",
            server.name
        )
    })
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
            let mut env = parse_env(&app.env(&placement(app.extra_ports.len())));
            env.extend([
                ("IMAGE".to_owned(), "docker.io/library/node:22-bookworm".to_owned()),
                ("T3_VERSION".to_owned(), "0.1.16".to_owned()),
                ("HUB_CA".to_owned(), "2d2d".to_owned()),
            ]);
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
