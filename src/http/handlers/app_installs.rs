use hub_ops::Engine;
use hub_ops::proxy::Protocol;
use laravel::config::Section;
use laravel::inertia;
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::config::hub::Hub;
use crate::models::{Database, Project, Proxy, Server, Service};
use crate::support::deploys::{self, Action};
use crate::support::proxies::{self, Attachment};
use crate::support::{authentik, catalog};

#[laravel::input]
#[validate(authenticated)]
pub struct NewInstall {
    /// `local`, or a server's UUID.
    #[validate(required, max_length(36))]
    pub server: String,
    #[validate(max_length(253))]
    pub hostname: Option<String>,
    pub proxy: Option<String>,
}

/// Installs a catalog app as an ordinary service in the Apps project: its Compose file with
/// fresh secrets, its database adopted for backups, an optional domain, then the first deploy.
pub async fn store(
    hub: Section<Hub>,
    Params(key): Params<String>,
    Valid(form): Valid<NewInstall>,
) -> laravel::Result<Redirect> {
    let Some(app) = catalog::find(&key) else {
        laravel::abort!(404);
    };
    let service = install(&hub, app, &form, &[]).await?;

    Ok(redirect!(super::services::show, &service))
}

/// The install itself, shared with the SSO page, which adds Authentik's first admin as `extra`
/// variables.
pub async fn install(
    hub: &Hub,
    app: &'static catalog::App,
    form: &NewInstall,
    extra: &[(&str, String)],
) -> laravel::Result<Service> {
    let server_id = match form.server.as_str() {
        "local" => None,
        value => match Server::by_uuid(value).await? {
            Some(server) => server.placement(),
            None => invalid!(server => "Pick a server."),
        },
    };
    let machine = Server::machine(server_id).await?;
    let hostname = form.hostname.as_deref().map(str::trim).filter(|h| !h.is_empty());
    if hostname.is_some() && machine.as_ref().and_then(Server::wireguard_ip).is_none() {
        invalid!(hostname => "Domains need the app on a machine in the WireGuard network.");
    }
    if hostname.is_some_and(|h| !hub_ops::proxy::is_valid_hostname(h)) {
        invalid!(hostname => "Use a full hostname such as grafana.example.com.");
    }
    let proxy = match (hostname, form.proxy.as_deref()) {
        (None, _) => None,
        (Some(_), None) => invalid!(proxy => "Pick the proxy that serves the domain."),
        (Some(_), Some(uuid)) => match Proxy::by_uuid(uuid).await? {
            Some(proxy) => Some(proxy),
            None => invalid!(proxy => "Pick a proxy."),
        },
    };
    let Some(placement) = catalog::place(app, server_id, machine.as_ref(), hostname).await? else {
        invalid!(server => "That server has no WireGuard address yet. Join it to the network first.");
    };

    let project = apps_project().await?;
    let name = unique_name(&project, app.name).await?;
    let mut service = create!(Service {
        project: &project,
        server_id,
        name: &name,
        app_name: Service::app_name_for(&name),
        compose: app.compose,
        env: Some(
            app.env(&placement)
                + &extra
                    .iter()
                    .map(|(key, value)| format!("{key}={value}\n"))
                    .collect::<String>()
        ),
    })
    .await?;

    if let Some(database) = app.database {
        adopt(&service, database).await?;
    }

    let mut report = vec![format!("Installing {}. {}", app.name, app.first_login)];
    if authentik::Client::of(&service).is_some()
        && let Some(sign_in) = authentik::default_for(project.id).await?
    {
        report.push(match authentik::link(&mut service, &sign_in).await {
            Ok(_) => format!("It signs in through {} once both are up.", sign_in.name),
            Err(error) => format!("Not linked to Authentik: {error}"),
        });
    }
    if let (Some(hostname), Some(proxy)) = (hostname, proxy) {
        let route = Attachment {
            hostname,
            protocol: Protocol::Http,
            scope: proxies::scope_for(hostname),
            port: i64::from(placement.web_port),
            public_port: None,
            srv_service: None,
            proxied: false,
            managed: false,
        };
        report.push(
            proxies::attach(hub, proxies::Target::Service(&service), proxy, route)
                .await?
                .0,
        );
    }

    deploys::start(&service, Action::Deploy, hub.clone()).await?;
    inertia::flash("toast", report.join("\n"))?;

    Ok(service)
}

/// Apps live apart from the user's own projects, in one project made on the first install.
async fn apps_project() -> laravel::Result<Project> {
    match Project::query().filter(Project::name.eq(APPS_PROJECT)).first().await? {
        Some(project) => Ok(project),
        None => create!(Project { name: APPS_PROJECT }).await,
    }
}

pub const APPS_PROJECT: &str = "Apps";

/// The app's name, numbered when the project already has a service called that.
async fn unique_name(project: &Project, base: &str) -> laravel::Result<String> {
    let names: Vec<String> = Service::query()
        .filter(Service::project_id.eq(project.id))
        .get()
        .await?
        .into_iter()
        .map(|s| s.name)
        .collect();

    Ok((1..)
        .map(|n| if n == 1 { base.to_owned() } else { format!("{base} {n}") })
        .find(|candidate| !names.contains(candidate))
        .unwrap_or_else(|| base.to_owned()))
}

async fn adopt(service: &Service, compose_name: &str) -> laravel::Result<()> {
    let stack = service.stack().map_err(|e| laravel::Error::msg(e.to_string()))?;
    let Some(compose) = stack.services.iter().find(|s| s.name == compose_name) else {
        return Ok(());
    };
    let Some(engine) = Engine::detect(&compose.image) else {
        return Ok(());
    };

    create!(Database {
        project_id: service.project_id,
        server_id: service.server_id,
        service_id: Some(service.id),
        name: format!("{}-{compose_name}", service.app_name),
        engine: engine.key(),
        version: compose.image.rsplit_once(':').map(|(_, tag)| tag.to_owned()),
        container: stack.container_name(compose_name),
        database_name: None,
        username: None,
        password: None,
        root_password: None,
        log: None,
        runner: None,
    })
    .await?;

    Ok(())
}
