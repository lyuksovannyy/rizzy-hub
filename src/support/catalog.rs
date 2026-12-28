//! One-click installs of supporting services. An entry is a vetted Compose file plus the
//! variables it needs, installed as an ordinary service so deploys, domains, databases and
//! backups treat it like any other. Each entry says how many copies there may be and where
//! (`Topology`); whatever installs one asks `taken` and `unfit` first, and the unique
//! `app_installs.singleton_key` settles what two requests at once can't see of each other.

use std::collections::{BTreeMap, BTreeSet};

use hub_ops::Runtime;
use hub_ops::garage;
use hub_ops::setup::{Check, CheckStatus, OLD_NETWORKS_STAY};
use laravel::model::update;
use laravel::str::random;
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::models::{AppInstall, InstallRole, S3Destination, Server, Service, ServiceDomain};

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
    /// Nobody signs in to it.
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct App {
    pub key: &'static str,
    pub name: &'static str,
    pub summary: &'static str,
    /// How to sign in to a new install the first time. For one that is there, see `sign_in_to`.
    #[serde(skip)]
    pub first_login: &'static str,
    pub topology: Topology,
    pub sign_on: SignOn,
    /// The page that manages it, for an app with one of its own.
    pub page: Option<&'static str>,
    /// The image repositories, without their registry, that mark a service as this app, however
    /// it was created. An app on somebody else's image has none, and only the hub's own record
    /// tells it.
    #[serde(skip)]
    pub images: &'static [&'static str],
    /// Empty for Garage, which is no service: `handlers::s3_installs` installs it.
    #[serde(skip)]
    pub compose: &'static str,
    /// The `fingerprint` of every Compose file the catalog ever had for it, newest last, which
    /// tells an install that may get the current file from one somebody edited.
    #[serde(skip)]
    pub releases: &'static [&'static str],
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

/// How often an install starts over when MariaDB ends it over a deadlock.
pub const INSTALL_ATTEMPTS: u32 = 3;

/// T3 Code runs on a plain Node image, so nothing marks its services but the hub's record of
/// them. `support::agents` installs it.
pub const T3_CODE: App = App {
    key: "t3code",
    name: "T3 Code",
    summary: "Coding agents such as Claude Code and Codex in the browser, on every server through linked copies.",
    first_login: "Sign in to Claude or ChatGPT inside T3 Code with your own account.",
    topology: Topology::PerServer,
    sign_on: SignOn::Guard,
    page: None,
    images: &[],
    compose: include_str!("../../resources/catalog/t3code.yml"),
    releases: &[],
    web: Port {
        variable: "PORT",
        default: 3773,
    },
    extra_ports: &[],
    secrets: &[],
    database: None,
};

/// The S3 server for backups: a unit of its own on the server, which the hub knows by the
/// destination it added for it.
pub const GARAGE: App = App {
    key: "garage",
    name: "Garage",
    summary: "Small S3 server that keeps backups in a bucket on one of your own machines.",
    first_login: "Nobody signs in to it. The hub makes the bucket and its keys, and adds it as the last destination for backups.",
    topology: Topology::PerServer,
    sign_on: SignOn::None,
    page: None,
    images: &[],
    compose: "",
    releases: &[],
    web: Port {
        variable: "PORT",
        default: 3900,
    },
    extra_ports: &[],
    secrets: &[],
    database: None,
};

pub const APPS: [App; 5] = [
    App {
        key: "forgejo",
        name: "Forgejo",
        summary: "Git server with issues, pull requests and packages, on PostgreSQL.",
        first_login: "The hub makes its admin once a new install runs: sign in with ADMIN_USERNAME and ADMIN_PASSWORD from the service's environment. Registration starts closed.",
        topology: Topology::Single,
        sign_on: SignOn::Oidc,
        page: None,
        images: &["forgejo/forgejo"],
        compose: include_str!("../../resources/catalog/forgejo.yml"),
        releases: &[
            "acd0e843ca584e89ac23bd9b238f5967a7ab58ab78552d300d502723ad314b9d",
            "2fcaa965e91f6c9ea238a3b548181b836836511ba96148b3dce15db4403f0c40",
            "c6ad00cf9608c483d570eb6db791f7e39c88e90fc0a20ca6b022ba7d052c86c5",
        ],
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
        topology: Topology::CoreWithOutposts,
        sign_on: SignOn::Provider,
        page: Some("/sso"),
        images: &["goauthentik/server"],
        compose: include_str!("../../resources/catalog/authentik.yml"),
        releases: &[
            "4ba27925038905ede26021a48737c124e5ec704bae4cde29b1ea8330473e5522",
            "9a418e3d9f6bd2cfa013faaa0e3140e5beedd07b6ae9f09522b094e419f2bb97",
            "5d2faa236b4874202b433fdd6e2c89fd79b530bae8c7bf7b786c4478118f2a1c",
        ],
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
        summary: "Dashboards and alerting, with the proxies' access logs in its Loki and panels you can embed.",
        first_login: "Sign in as admin with ADMIN_PASSWORD from the service's environment.",
        topology: Topology::Single,
        sign_on: SignOn::Oidc,
        page: None,
        images: &["grafana/grafana", "grafana/grafana-oss", "grafana/grafana-enterprise"],
        compose: include_str!("../../resources/catalog/grafana.yml"),
        releases: &[
            "7f416d4f383beb98ed731bd0be0790387496f697f74e43e3f3887e7541599ff3",
            "236594feadcc2f35b8ca2e9c5f623cb016f7078e910d80f6c3790976af4ee588",
            "b07ecb8ebe3072f89344f9b6c0ad652fd720462f4d50644540f59f9655d29256",
        ],
        web: Port {
            variable: "PORT",
            default: 3000,
        },
        extra_ports: &[LOKI_PORT],
        secrets: &["ADMIN_PASSWORD"],
        database: None,
    },
    GARAGE,
];

pub fn find(key: &str) -> Option<&'static App> {
    APPS.iter().find(|app| app.key == key)
}

/// Whether a service runs `app`, told by its images so edited or hand-written installs count. One
/// service may run several apps.
pub fn runs(service: &Service, app: &App) -> bool {
    hub_ops::compose::images(&service.compose, &service.variables())
        .iter()
        .any(|image| app.is_image(image))
}

/// The app whose variables a service's environment holds: the one the hub installed there while
/// it still runs, else the first its images name. Says too whether it is the hub's own install.
async fn main_app(service: &Service) -> laravel::Result<Option<(&'static App, bool)>> {
    let record = AppInstall::query()
        .filter(AppInstall::service_id.eq(service.id))
        .first()
        .await?;
    let recorded = record.and_then(|record| find(&record.app_key));

    Ok(recorded
        .into_iter()
        .chain(&APPS)
        .find(|app| runs(service, app))
        .map(|app| (app, recorded == Some(app))))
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

/// Every catalog app that runs somewhere, the hub's own installs before the ones it only found. A
/// service is there once for each app it runs.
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
        .flat_map(|service| {
            let mut record = records.remove(&service.id);
            let unreadable = service.stack().is_err();
            APPS.iter()
                .filter_map(|app| {
                    let record = record.take_if(|record| record.app_key == app.key);
                    // The record alone tells an outpost, an app without images of its own, and one
                    // whose Compose file can't be read right now.
                    let by_record = record.as_ref().is_some_and(|record| {
                        record.role == InstallRole::Outpost || app.images.is_empty() || unreadable
                    });
                    (by_record || runs(&service, app)).then(|| Installed {
                        app,
                        service: service.clone(),
                        record,
                    })
                })
                .collect::<Vec<_>>()
        })
        .collect();
    found.sort_by_key(|install| install.record.is_none());

    Ok(found)
}

/// Every Garage on one of the hub's servers, with the server it is on.
pub async fn garages() -> laravel::Result<Vec<(S3Destination, Server)>> {
    let servers = Server::query().get().await?;

    Ok(S3Destination::by_priority()
        .await?
        .into_iter()
        .filter(|destination| destination.region == garage::REGION)
        .filter_map(|destination| {
            let server = servers.iter().find(|server| destination.is_on(Some(server)))?;
            Some((destination, server.clone()))
        })
        .collect())
}

/// Why the hub takes no more copies of `app` anywhere, naming the machine the one it has runs on.
pub async fn taken(app: &App) -> laravel::Result<Option<String>> {
    if app.topology == Topology::PerServer {
        return Ok(None);
    }
    let Some(Installed { service, .. }) = installed()
        .await?
        .into_iter()
        .find(|install| install.app.key == app.key && install.role() != InstallRole::Outpost)
    else {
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

/// Gives up the app's place when the service that holds it was edited into something else. It
/// looks at that very service, because another request may have taken the place a moment ago.
pub async fn release(app: &App) -> laravel::Result<()> {
    let Some(record) = AppInstall::query()
        .filter(AppInstall::singleton_key.eq(app.key))
        .first()
        .await?
    else {
        return Ok(());
    };
    let service = Service::find(record.service_id).await?;
    let holds = service.is_some_and(|service| service.stack().is_err() || runs(&service, app));
    if !holds {
        record.delete().await?;
    }

    Ok(())
}

/// Belongs first in an install's transaction: a write that changes nothing, which makes SQLite wait
/// for its turn. One that begins with a read fails at once when another request wrote after it.
pub async fn take_turn() -> laravel::Result<()> {
    AppInstall::query().filter(AppInstall::id.eq(0)).delete().await?;

    Ok(())
}

/// Why `app` can't go on a machine, whatever runs elsewhere. `None` is the hub's own machine
/// before it was added as a server.
pub fn unfit(app: &App, server: Option<&Server>) -> Option<String> {
    problem_with(app, server).map(|problem| problem.told(app, server.map(|server| server.name.as_str())))
}

/// The same for a page that names the machine itself: machines with one problem get the same words.
pub fn unfit_there(app: &App, server: Option<&Server>) -> Option<String> {
    problem_with(app, server).map(|problem| problem.told(app, None))
}

enum Unfit {
    Unreachable,
    Engine(String),
    Names(Check),
    NoWireGuard,
    Other(String),
}

impl Unfit {
    /// In words that begin with the machine's name, if one is given.
    fn told(self, app: &App, machine: Option<&str>) -> String {
        let it = |named: &str, unnamed: &str| match machine {
            Some(name) => format!("{name} {named}"),
            None => unnamed.to_owned(),
        };
        match self {
            Self::Unreachable => {
                it("was unreachable", "Unreachable") + " when last checked. Check it again on its server page."
            }
            Self::Engine(problem) => {
                it("failed", "Failed")
                    + &format!(" its last check: {problem}. Fix that and check it again on its server page.")
            }
            Self::Names(check) => format!(
                "{} is several containers, and {}{}. {} Then check it again on its server page.",
                app.name,
                machine.map(|name| format!("on {name} ")).unwrap_or_default(),
                check.detail,
                check.hint.unwrap_or_default().trim_end_matches(OLD_NETWORKS_STAY)
            ),
            Self::NoWireGuard => {
                it("isn't", "Not") + " in the WireGuard network yet. Connect it on its server page first."
            }
            Self::Other(reason) => reason,
        }
    }
}

fn problem_with(app: &App, server: Option<&Server>) -> Option<Unfit> {
    let Some(server) = server else {
        return (app.topology == Topology::PerServer).then(|| {
            Unfit::Other("Add this machine on the Servers page and connect it to WireGuard first.".to_owned())
        });
    };
    // The hub reaches its own machine without SSH, and there an app can listen on every interface...
    if server.local && app.topology != Topology::PerServer {
        return names_problem(app, server).map(Unfit::Names);
    }
    if server.status == "unreachable" && !server.local {
        return Some(Unfit::Unreachable);
    }

    if app.key == GARAGE.key {
        if let Some(refusal) = server.podman_only(app.name) {
            return Some(Unfit::Other(refusal));
        }
        if server.status == "new" {
            return Some(Unfit::Other(format!(
                "{} isn't set up yet. Finish that on its server page first.",
                server.name
            )));
        }
    }

    if let Some(problem) = engine_problem(server) {
        return Some(Unfit::Engine(problem));
    }
    if let Some(check) = names_problem(app, server) {
        return Some(Unfit::Names(check));
    }

    server.wireguard_ip().is_none().then_some(Unfit::NoWireGuard)
}

/// What the last check found wrong that no container starts without.
fn engine_problem(server: &Server) -> Option<String> {
    // The hub itself runs in its own machine's engine...
    if server.local {
        return None;
    }

    server
        .preflight_report()?
        .checks
        .into_iter()
        .find(|check| {
            check.status == CheckStatus::Fail && matches!(check.key.as_str(), "podman" | "subids" | "docker" | "access")
        })
        .map(|check| check.detail)
}

/// Why an app of several containers can't work on a machine: its last check found that containers
/// don't find each other by name there.
fn names_problem(app: &App, server: &Server) -> Option<Check> {
    if !has_several_containers(app) {
        return None;
    }

    server
        .preflight_report()?
        .checks
        .into_iter()
        .find(|check| check.key == "names" && check.status != CheckStatus::Ok)
}

fn has_several_containers(app: &App) -> bool {
    hub_ops::compose::images_by_service(app.compose).len() > 1
}

/// What to do before `app` goes on a machine that is fit for it as far as the hub knows. A check from
/// before the hub looked at names says nothing about them, and the app may not work there.
pub fn advice(app: &App, server: Option<&Server>) -> Option<String> {
    let server = server.filter(|server| server.runtime_kind() == Runtime::Podman && has_several_containers(app))?;
    let checks = server
        .preflight_report()
        .map(|report| report.checks)
        .unwrap_or_default();
    let knows = checks.iter().any(|check| check.key == "names");
    // Podman before 4.6 never tells, so another check would change nothing.
    let never_tells = checks.iter().filter(|check| check.key == "podman").any(|check| {
        let mut numbers = check
            .detail
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|part| part.parse::<u32>().ok());
        numbers
            .next()
            .zip(numbers.next())
            .is_some_and(|version| version < (4, 6))
    });

    (!knows && !never_tells).then(|| {
        "Check it on its server page first: the hub doesn't know yet whether containers find each other by name there."
            .to_owned()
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
    /// Whether an image is this app's, whatever registry and version it names.
    pub fn is_image(&self, image: &str) -> bool {
        let image = image.split('@').next().unwrap_or_default();
        // The first colon after the last slash, as a tag still holding a variable has colons too...
        let name_at = image.rfind('/').map_or(0, |slash| slash + 1);
        let end = image[name_at..].find(':').map_or(image.len(), |colon| name_at + colon);
        let repository = &image[..end];

        self.images.iter().any(|name| {
            repository
                .strip_suffix(name)
                .is_some_and(|registry| registry.is_empty() || registry.ends_with('/'))
        })
    }

    /// How to sign in to a copy that is there. One from before the hub made accounts, or somebody's
    /// own, has none of the variables `first_login` speaks of.
    pub fn sign_in_to(&self, service: &Service) -> &'static str {
        let variables = service.variables();
        let has_account = ["ADMIN_USERNAME", "ADMIN_PASSWORD"]
            .iter()
            .any(|name| variables.contains_key(*name));
        if has_account || !self.first_login.contains("ADMIN_PASSWORD") {
            return self.first_login;
        }

        "The hub made no account in this copy. Sign in with the one you set up in it yourself."
    }

    /// Whether a Compose file is one the catalog handed out, now or earlier, that nobody edited.
    /// Only such a file may be replaced with the current one.
    pub fn released(&self, compose: &str) -> bool {
        self.releases.contains(&fingerprint(compose).as_str())
    }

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
/// address is left alone, and so is everything in a Compose file somebody wrote or edited: there
/// only the variables it reads change. Returns lines for the deploy log when something changed, or
/// when an edited file of an install left something out.
pub async fn keep_current(service: &mut Service) -> laravel::Result<Option<String>> {
    // Its repository keeps it, and so do the files overridden there...
    if service.source().is_some() {
        return Ok(None);
    }
    let vars = service.variables();
    let Some(bind_ip) = vars.get("BIND_IP") else {
        return Ok(None);
    };
    let Some((app, recorded)) = main_app(service).await? else {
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

    // An install from before the catalog file used a variable gets the file that reads it.
    let replaced = changes.keys().any(|key| !reads(&service.compose, key)) && app.released(&service.compose);
    let compose = if replaced {
        app.compose.to_owned()
    } else {
        service.compose.clone()
    };
    let note = if recorded && !app.released(&compose) {
        // Beside what changed, the ports a later catalog file added and this install never got...
        let new_ports = app.extra_ports.iter().map(|port| port.variable);
        let wanted: Vec<&str> = changes
            .keys()
            .copied()
            .chain(new_ports.filter(|name| !vars.contains_key(*name)))
            .collect();
        left_out(app, &compose, &wanted)
    } else {
        None
    };
    changes.retain(|key, _| reads(&compose, key));
    if changes.is_empty() {
        return Ok(note);
    }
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

    let updated = match replaced {
        true => format!("▸ Updated {line} and the Compose file, which was an earlier version from the catalog"),
        false => format!("▸ Updated {line}"),
    };
    Ok(Some(
        [Some(updated), note]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("\n"),
    ))
}

/// What to do about a deploy's `wanted` variables in an install whose Compose file somebody edited:
/// the hub neither replaces that file nor lets a variable go missing from it without a word.
fn left_out(app: &App, compose: &str, wanted: &[&str]) -> Option<String> {
    let missing: Vec<&str> = wanted
        .iter()
        .copied()
        .filter(|name| reads(app.compose, name) && !reads(compose, name))
        .collect();
    if missing.is_empty() {
        return None;
    }
    let lines = app
        .compose
        .lines()
        .filter(|line| missing.iter().any(|name| reads(line, name)))
        .map(|line| format!("\n    {}", line.trim()))
        .collect::<String>();

    Some(format!(
        "! Its Compose file was edited, so the hub left it alone, but the file doesn't use {}. In the catalog's file these lines do:{lines}",
        missing.join(", ")
    ))
}

/// Whether a Compose file uses the variable, in any of the forms Compose has for it.
pub fn reads(compose: &str, variable: &str) -> bool {
    ["${", "$"].iter().any(|opening| {
        compose
            .split(&format!("{opening}{variable}"))
            .skip(1)
            .any(|rest| !rest.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_'))
    })
}

/// A Compose file's hash, the same whatever line endings and final newline a form gave it.
fn fingerprint(compose: &str) -> String {
    let lines: Vec<&str> = compose.trim_end().lines().collect();

    hex::encode(Sha256::digest(lines.join("\n")))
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
pub(crate) fn hub_host() -> String {
    url::Url::parse(&laravel::config().app.url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_else(|| "localhost".to_owned())
}

/// Host ports that are taken on a machine: those its services publish, read from their Compose
/// files, and those its proxy listens on.
async fn published_ports(server_id: Option<u64>) -> laravel::Result<BTreeSet<u16>> {
    let query = Service::query();
    let services = match server_id {
        Some(id) => query.filter(Service::server_id.eq(id)).get().await?,
        None => query.filter(Service::server_id.is_null()).get().await?,
    };

    let published = services
        .iter()
        .filter_map(|service| service.stack().ok())
        .flat_map(|stack| stack.services)
        .flat_map(|service| service.ports)
        .filter_map(|spec| host_port(&spec));

    Ok(published
        .chain(super::proxy_ports::taken_by_proxy(server_id).await?)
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
        for app in APPS.iter().filter(|app| !app.compose.is_empty()) {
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
    fn every_compose_file_is_among_its_releases() {
        for app in APPS.iter().filter(|app| !app.images.is_empty()) {
            assert_eq!(
                app.releases.last().copied(),
                Some(fingerprint(app.compose).as_str()),
                "{}.yml changed: add this fingerprint to its releases and keep the earlier ones",
                app.key
            );
            assert!(app.released(&(app.compose.replace('\n', "\r\n") + "\r\n")));
            assert!(!app.released(&app.compose.replacen("volumes:", "volumes: # mine", 1)));
        }
    }

    #[test]
    fn an_image_is_an_apps_by_its_whole_repository() {
        let grafana = find("grafana").unwrap();
        for image in [
            "grafana/grafana",
            "docker.io/grafana/grafana:13.3.3",
            "registry.lan:5000/grafana/grafana",
            "docker.io/grafana/grafana-oss:12.0.0@sha256:0123",
            "mirror.lan/docker.io/grafana/grafana-enterprise:12.0.0",
            "docker.io/grafana/grafana:${TAG:?set a tag}",
        ] {
            assert!(grafana.is_image(image), "{image}");
        }
        for image in [
            "docker.io/grafana/grafana-image-renderer:4.0.0",
            "docker.io/mygrafana/grafana:1",
            "docker.io/grafana/loki:3.7.11",
        ] {
            assert!(!grafana.is_image(image), "{image}");
        }
        assert!(!T3_CODE.is_image("docker.io/library/node:22-bookworm"));
    }

    #[test]
    fn a_variable_is_read_in_every_form_compose_has() {
        for compose in ["a: ${PORT}", "a: ${PORT:-80}", "a: $PORT", "a: ${PORT_2} ${PORT?no}"] {
            assert!(reads(compose, "PORT"), "{compose}");
        }
        assert!(!reads("a: ${PORT_2} $PORTS PORT", "PORT"));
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
