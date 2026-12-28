use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde::Serialize;
use serde_json::{Value, json};

use crate::http::handlers::s3_destinations::only_copies;
use crate::http::handlers::service_backups::stored;
use crate::models::{
    AgentInstance, AppInstall, Deployment, InstallRole, Outpost, Project, Proxy, S3Destination, Server, Service,
    ServiceDomain, User,
};
use crate::support::catalog::{self, App, GARAGE, Installed, SignOn};
use crate::support::outposts::is_silent;
use crate::support::sso_wiring::{self, Connection, State};
use crate::support::{agents, authentik_setup, deploys, forgejo, harnesses};

/// An app as its card, its row and its own page show it.
#[derive(Serialize)]
struct Entry {
    #[serde(flatten)]
    app: &'static App,
    /// How to sign in to the copy there is, or the first time to a new one.
    first_login: &'static str,
    installs: Vec<Install>,
    /// Why no machine can take another copy.
    blocked: Option<String>,
    hosts: Vec<Host>,
}

#[derive(Serialize)]
struct Install {
    uuid: laravel::str::Uuid,
    /// Where it is looked after.
    page: String,
    name: String,
    /// What to draw: the service's own, else the app's logo.
    icon: Option<String>,
    color: Option<String>,
    status: String,
    /// The last line of the deploy that failed, or why storage doesn't take a file.
    failure: Option<String>,
    role: InstallRole,
    /// The hub installed it; otherwise it only recognised the image.
    managed: bool,
    /// The T3 Code people open; `None` for apps without a main copy.
    main: Option<bool>,
    /// What the last linking run said about a T3 Code.
    link: Option<String>,
    project: Option<String>,
    host: Machine,
    url: Option<String>,
    /// `None` while there is nothing to connect, such as a T3 Code without a public name.
    sign_in: Option<SignIn>,
    open_registration: Option<forgejo::OpenRegistration>,
    /// The backups of a T3 Code, for the question whether they go with it.
    stored: Option<Value>,
    /// Good backups that only this Garage has.
    only_copies: Option<usize>,
    created_at: laravel::time::Timestamp,
}

#[derive(Clone, Serialize)]
pub struct Machine {
    /// `local`, or the server's UUID.
    key: String,
    /// The server's page. The hub's own machine has none until it is added.
    server: Option<laravel::str::Uuid>,
    name: String,
    local: bool,
    status: Option<String>,
    icon: Option<String>,
    color: Option<String>,
}

#[derive(Serialize)]
pub struct Host {
    #[serde(flatten)]
    pub machine: Machine,
    /// Why the app can't go here.
    pub reason: Option<String>,
    /// What to know before it goes here.
    pub note: Option<String>,
}

/// A coding agent T3 Code can carry.
#[derive(Serialize)]
struct HarnessChoice {
    key: &'static str,
    name: &'static str,
    chosen: bool,
}

/// How people get in to one copy, as far as the hub's Authentik goes.
#[derive(Serialize)]
struct SignIn {
    /// `wired`, `not_wired` and so on from `sso_wiring::State`, `not_supported`, or how far the
    /// setup of an Authentik got.
    state: Value,
    /// The Authentik it goes through.
    through: Option<String>,
    /// Why it isn't wired, or what to look at although it is.
    problem: Option<String>,
}

/// Every app the hub can install: where it runs, and where it still could.
pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    let entries = entries(&catalog::APPS.iter().collect::<Vec<_>>()).await?;

    Ok(inertia::render(
        "Apps/Index",
        props! {
            catalog => entries,
            proxies => proxies().await?,
            username => forgejo::username_for(&user.email),
        },
    ))
}

/// One app: the copies there are, and installing it.
pub async fn show(Params(key): Params<String>, Authenticated(user): Authenticated<User>) -> laravel::Result<Response> {
    let Some(app) = catalog::find(&key) else {
        laravel::abort!(404);
    };
    if app.key == "authentik" {
        return Ok(Redirect::to("/sso").into_response());
    }
    let harnesses = match app.key == catalog::T3_CODE.key {
        true => Some(harness_choices().await?),
        false => None,
    };
    let app = entries(&[app]).await?.remove(0);

    Ok(inertia::render(
        "Apps/Show",
        props! {
            app,
            harnesses,
            proxies => proxies().await?,
            username => forgejo::username_for(&user.email),
        },
    )
    .into_response())
}

async fn entries(apps: &[&'static App]) -> laravel::Result<Vec<Entry>> {
    deploys::recover().await?;
    let installed = catalog::installed().await?;
    let this_machine = Server::this_machine().await?;
    let mut servers = vec![this_machine];
    servers.extend(Server::placeable().await?.into_iter().map(Some));

    let connections = sso_wiring::connections().await?;

    let mut entries = Vec::new();
    for app in apps {
        let mut installs = Vec::new();
        let copies = installed.iter().filter(|install| install.app.key == app.key);
        let first_login = copies
            .clone()
            .next()
            .map_or(app.first_login, |copy| app.sign_in_to(&copy.service));
        for install in copies {
            installs.push(install_row(install, &servers, &connections).await?);
        }
        if app.key == GARAGE.key {
            let only_copies = only_copies(&S3Destination::by_priority().await?).await?;
            installs.extend(catalog::garages().await?.into_iter().map(|(garage, server)| {
                let alone = only_copies.get(&garage.id).copied().unwrap_or_default();
                garage_row(garage, server, alone)
            }));
        }
        let hosts = servers
            .iter()
            .map(|server| {
                let machine = machine(server.as_ref());
                let reason = catalog::unfit(app, server.as_ref()).or_else(|| {
                    (app.topology == catalog::Topology::PerServer && installs.iter().any(|i| i.host.key == machine.key))
                        .then(|| format!("{} is already on it.", app.name))
                });
                let note = match reason {
                    Some(_) => None,
                    None => catalog::advice(app, server.as_ref()),
                };
                Host { machine, reason, note }
            })
            .collect();
        entries.push(Entry {
            app,
            first_login,
            installs,
            blocked: catalog::taken(app).await?,
            hosts,
        });
    }

    Ok(entries)
}

/// `None` is the hub's own machine before it was added as a server.
pub fn machine(server: Option<&Server>) -> Machine {
    match server {
        Some(server) => Machine {
            key: match server.local {
                true => "local".to_owned(),
                false => server.uuid.to_string(),
            },
            server: Some(server.uuid),
            name: server.name.clone(),
            local: server.local,
            status: Some(server.status.clone()),
            icon: server.icon.clone(),
            color: server.color.clone(),
        },
        None => Machine {
            key: "local".to_owned(),
            server: None,
            name: "This machine".to_owned(),
            local: true,
            status: None,
            icon: None,
            color: None,
        },
    }
}

async fn install_row(
    install: &Installed,
    servers: &[Option<Server>],
    connections: &[Connection],
) -> laravel::Result<Install> {
    let service = &install.service;
    let project = Project::find_or_fail(service.project_id).await?;
    let host = match service.server_id {
        Some(id) => servers
            .iter()
            .find(|server| server.as_ref().is_some_and(|s| s.id == id)),
        None => servers.first(),
    };
    let latest = Deployment::query()
        .filter(Deployment::service_id.eq(service.id))
        .order_by(Deployment::id.desc())
        .first()
        .await?;
    let silent = match Outpost::find_for(service).await? {
        Some(outpost) => is_silent(&outpost, service).await?,
        None => false,
    };
    let status = match &latest {
        Some(latest) if latest.is_active() && latest.action == "remove" => "removing",
        Some(latest) if latest.is_active() && latest.action == "stop" => "stopping",
        Some(latest) if latest.is_active() && latest.action == "restore" => "restoring",
        Some(latest) if latest.is_active() && service.status == "updating" => "updating",
        Some(latest) if latest.is_active() => "deploying",
        // Its container may run and still not answer the proxy...
        _ if silent => "unreachable",
        _ => &service.status,
    };
    let agent = AgentInstance::query()
        .filter(AgentInstance::service_id.eq(service.id))
        .first()
        .await?;
    let mut domains = ServiceDomain::query()
        .filter(ServiceDomain::service_id.eq(service.id))
        .filter(ServiceDomain::protocol.eq("http"))
        .get()
        .await?;
    ServiceDomain::by_reach(&mut domains);
    let url = match domains.iter().find(|domain| !domain.managed) {
        _ if agent.is_some() => agents::browser_address(service).await?,
        Some(domain) => Some(format!("https://{}/", domain.hostname)),
        None => service.variables().remove("ROOT_URL"),
    };

    Ok(Install {
        uuid: service.uuid,
        page: format!("/services/{}", service.uuid),
        name: service.name.clone(),
        icon: Some(
            service
                .icon
                .clone()
                .unwrap_or_else(|| format!("brand:{}", install.app.key)),
        ),
        color: service.color.clone(),
        status: status.to_owned(),
        failure: latest
            .filter(|_| status == "failed")
            .and_then(|latest| failure_in(latest.log.as_deref()?)),
        role: install.role(),
        managed: install.record.is_some(),
        main: agent.as_ref().map(|agent| agent.main),
        stored: match agent {
            Some(_) => Some(stored(service).await?),
            None => None,
        },
        only_copies: None,
        link: agent.and_then(|agent| agent.pairing),
        project: Some(project.name),
        host: machine(host.and_then(Option::as_ref)),
        url,
        sign_in: sign_in(install, connections).await?,
        open_registration: (install.app.key == "forgejo")
            .then(|| forgejo::open_registration(service))
            .flatten(),
        created_at: service.created_at,
    })
}

/// A Garage, as the destination the hub added for it stands: its test writes a file and deletes it.
fn garage_row(destination: S3Destination, server: Server, only_copies: usize) -> Install {
    let status = match destination.status.as_str() {
        "ok" => "running",
        "failed" => "failed",
        _ => "unknown",
    };

    Install {
        uuid: destination.uuid,
        page: "/s3".to_owned(),
        name: destination.name,
        icon: Some(format!("brand:{}", GARAGE.key)),
        color: None,
        status: status.to_owned(),
        failure: destination.status_detail,
        role: InstallRole::Instance,
        managed: true,
        main: None,
        link: None,
        project: None,
        host: machine(Some(&server)),
        url: Some(destination.endpoint),
        sign_in: None,
        open_registration: None,
        stored: None,
        only_copies: Some(only_copies),
        created_at: destination.created_at,
    }
}

pub fn failure_in(log: &str) -> Option<String> {
    let (_, reason) = log.rsplit_once("✗ ")?;

    Some(reason.trim().chars().take(400).collect())
}

async fn sign_in(install: &Installed, connections: &[Connection]) -> laravel::Result<Option<SignIn>> {
    let service = &install.service;
    if let Some(outpost) = install
        .record
        .as_ref()
        .filter(|record| record.role == InstallRole::Outpost)
    {
        let core = match outpost.parent_id {
            Some(id) => AppInstall::find(id).await?,
            None => None,
        };
        let through = named(core.map(|core| core.service_id)).await?;
        return Ok(Some(SignIn {
            state: json!(if through.is_some() { State::Wired } else { State::Failed }),
            problem: through.is_none().then(|| "Its Authentik is gone.".into()),
            through,
        }));
    }
    if install.app.sign_on == SignOn::Provider {
        return Ok(Some(SignIn {
            state: json!(authentik_setup::settle(service).await?.state),
            through: None,
            problem: None,
        }));
    }

    // A T3 Code can have several names. The one that says most about it is one with a guard.
    let lines = || connections.iter().filter(|line| line.service == Some(service.uuid));
    let Some(line) = lines().find(|line| line.connected).or_else(|| lines().next()) else {
        return Ok((install.app.sign_on == SignOn::Oidc).then(|| SignIn {
            state: json!("not_supported"),
            through: None,
            problem: None,
        }));
    };
    let through = match line.authentik.filter(|_| line.connected) {
        Some(uuid) => Service::by_uuid(&uuid.to_string())
            .await?
            .map(|authentik| authentik.name),
        None => None,
    };

    Ok(Some(SignIn {
        state: json!(line.state),
        through,
        problem: line.problem.clone().or_else(|| line.blocked.clone()),
    }))
}

async fn named(service_id: Option<u64>) -> laravel::Result<Option<String>> {
    Ok(match service_id {
        Some(id) => Service::find(id).await?.map(|service| service.name),
        None => None,
    })
}

async fn harness_choices() -> laravel::Result<Vec<HarnessChoice>> {
    let chosen = agents::chosen_harnesses().await?;

    Ok(harnesses::ALL
        .iter()
        .map(|harness| HarnessChoice {
            key: harness.key,
            name: harness.name,
            chosen: chosen.contains(&harness.key),
        })
        .collect())
}

async fn proxies() -> laravel::Result<Vec<Value>> {
    let mut proxies = Vec::new();
    for proxy in Proxy::query().order_by(Proxy::id.asc()).get().await? {
        let server = Server::find_or_fail(proxy.server_id).await?;
        proxies.push(json!({ "uuid": proxy.uuid, "server": server.name }));
    }

    Ok(proxies)
}
