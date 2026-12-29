use hub_ops::proxy::{Protocol, Scope};
use laravel::config::Section;
use laravel::db;
use laravel::inertia;
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::config::backups::DEFAULTS;
use crate::config::hub::Hub;
use crate::models::{AppInstall, InstallRole, PendingAdmin, Project, Proxy, Server, Service, User};
use crate::support::catalog::Topology;
use crate::support::deploys::{self, Action};
use crate::support::proxies::{self, Attachment, NameFor};
use crate::support::{agents, authentik, authentik_setup, catalog, databases, forgejo, port_pairs, routing};

#[laravel::input]
#[validate(authenticated)]
pub struct NewInstall {
    /// `local`, or a server's UUID.
    #[validate(required, max_length(36))]
    pub server: String,
    #[validate(max_length(253))]
    pub hostname: Option<String>,
}

/// Installs a catalog app as an ordinary service in the project of installed apps: its Compose
/// file with fresh secrets, its database adopted for backups, an optional domain, then the first
/// deploy.
pub async fn store(
    hub: Section<Hub>,
    Authenticated(user): Authenticated<User>,
    Params(key): Params<String>,
    Valid(form): Valid<NewInstall>,
) -> laravel::Result<Redirect> {
    let Some(app) = catalog::find(&key) else {
        laravel::abort!(404);
    };
    // Its admin account is asked for there; without one nobody could sign in.
    if app.key == "authentik" {
        return Ok(Redirect::to("/sso"));
    }
    if app.key == catalog::T3_CODE.key {
        install_agents(&hub, &form).await?;
        return Ok(Redirect::back());
    }
    let extra = match app.key {
        "forgejo" => forgejo::first_variables(&user),
        _ => Vec::new(),
    };
    let created = create_service(&hub, app, &form, &extra, None).await?;
    created.deploy(&hub).await?;

    Ok(Redirect::back())
}

async fn install_agents(hub: &Hub, form: &NewInstall) -> laravel::Result<()> {
    let server = match form.server.as_str() {
        "local" => Server::this_machine().await?,
        uuid => Server::by_uuid(uuid).await?,
    };
    let Some(server) = server else {
        let reason = catalog::unfit(&catalog::T3_CODE, None).filter(|_| form.server == "local");
        invalid!(server => reason.unwrap_or_else(|| "Pick a server.".to_owned()));
    };
    if let Err(reason) = agents::install(hub, &server).await? {
        invalid!(server => reason);
    }
    let mut report = vec![format!(
        "Installing T3 Code on {}. The first start downloads it and takes a few minutes.",
        server.name
    )];
    report.extend(agents::ensure_proxy(hub).await?);
    inertia::flash("toast", report.join("\n"))?;

    Ok(())
}

/// An app's service that is set up but not deployed yet, so its installer can record what
/// belongs to it before anything runs.
#[must_use = "nothing runs until it is deployed"]
pub struct CreatedApp {
    pub service: Service,
    /// What happened so far, one line each, for the toast.
    pub report: Vec<String>,
}

impl CreatedApp {
    /// Starts the first deploy in the background and says what was done.
    pub async fn deploy(self, hub: &Hub) -> laravel::Result<Service> {
        deploys::start(&self.service, Action::Deploy, hub.clone()).await?;
        inertia::flash("toast", self.report.join("\n"))?;

        Ok(self.service)
    }
}

/// Everything of an install but the deploy: the service, its database adopted, its sign-in
/// and its domain. `extra` variables go after the app's own. `admin` is the account Authentik's
/// setup makes.
pub async fn create_service(
    hub: &Hub,
    app: &'static catalog::App,
    form: &NewInstall,
    extra: &[(&str, String)],
    admin: Option<PendingAdmin>,
) -> laravel::Result<CreatedApp> {
    let server_id = match form.server.as_str() {
        "local" => None,
        value => match Server::by_uuid(value).await? {
            Some(server) => server.placement(),
            None => invalid!(server => "Pick a server."),
        },
    };
    let machine = Server::machine(server_id).await?;
    if let Some(reason) = catalog::taken(app).await? {
        invalid!(server => reason);
    }
    if let Some(reason) = catalog::unfit(app, machine.as_ref()) {
        invalid!(server => reason);
    }
    let hostname = form
        .hostname
        .as_deref()
        .map(|name| name.trim().trim_end_matches('.').to_ascii_lowercase());
    let hostname = hostname.as_deref().filter(|name| !name.is_empty());
    if hostname.is_some() && machine.as_ref().and_then(Server::wireguard_ip).is_none() {
        invalid!(hostname => "Domains need the app on a machine in the WireGuard network.");
    }
    let proxy = match hostname {
        // Before the install takes the app's only place, or a corrected name would be refused...
        Some(hostname) => Some(proxy_for_install(hostname, server_id).await?),
        None => None,
    };

    catalog::release(app).await?;
    let turn = catalog::next_install().await;
    let created = db::transaction_with_attempts(catalog::INSTALL_ATTEMPTS, async |_| {
        catalog::take_turn().await?;
        let placement = match catalog::place(app, server_id, machine.as_ref(), hostname).await? {
            Ok(placement) => placement,
            Err(reason) => invalid!(server => reason),
        };
        let project = apps_project().await?;
        let name = unique_name(&project, app.name).await?;
        let backups = Service::backups_for(&project);
        let service = create!(Service {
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
            backup_enabled: backups.backup_enabled,
            backup_enabled_at: backups.backup_enabled_at,
            backup_schedule: backups.backup_schedule,
            backup_hour: backups.backup_hour,
            backup_keep: backups.backup_keep,
        })
        .await?;
        create!(AppInstall {
            service: &service,
            app_key: app.key,
            role: match app.topology {
                Topology::CoreWithOutposts => InstallRole::Core,
                Topology::Single | Topology::PerServer => InstallRole::Instance,
            },
            singleton_key: Some(app.key),
        })
        .await?;
        if let Some(admin) = &admin {
            authentik_setup::begin(&service, admin.clone()).await?;
        }

        Ok((service, placement.web_port))
    })
    .await;
    drop(turn);
    let (service, web_port) = match created {
        // Another request installed it since the check above...
        Err(error) if db::is_unique_violation(&error) => match catalog::taken(app).await? {
            Some(reason) => invalid!(server => reason),
            None => return Err(error),
        },
        created => created?,
    };

    let domain = hostname.zip(proxy);
    match furnish(hub, app, service.clone(), domain, web_port).await {
        Ok(created) => Ok(created),
        // Such as a name somebody else took since the check. Nothing runs yet, and a service left
        // behind would keep the app's only place...
        Err(error) => {
            if let Err(error) = proxies::detach(hub, &service).await {
                tracing::warn!(%error, service = service.name, "couldn't take back the domain of a failed install");
            }
            service.delete().await?;
            Err(error)
        }
    }
}

/// The proxy for a new app's domain, once the app may have that name.
async fn proxy_for_install(hostname: &str, server_id: Option<u64>) -> laravel::Result<Proxy> {
    let scope = proxies::scope_for(hostname);
    if scope == Scope::Internal {
        invalid!(hostname => "The app gets an .internal name by itself. Leave the domain empty, or use .lan or .home.");
    }
    proxies::check_new_name(hostname, NameFor::NewService).await?;
    let proxy = match routing::proxy_for(server_id, None, hostname, scope).await? {
        Ok(proxy) => proxy,
        Err(problem) => invalid!(hostname => problem),
    };
    proxies::check_name(&proxy, hostname, Protocol::Http, scope).await?;

    Ok(proxy)
}

/// What a new app's service gets before its first deploy: its database adopted, its sign-in and
/// its domain.
async fn furnish(
    hub: &Hub,
    app: &catalog::App,
    mut service: Service,
    domain: Option<(&str, Proxy)>,
    web_port: u16,
) -> laravel::Result<CreatedApp> {
    databases::adopt_detected(&service).await?;

    let mut report = vec![format!("Installing {}. {}", app.name, app.first_login)];
    if authentik::Client::of(&service).is_some()
        && let Some(sign_in) = authentik::default_for(service.project_id).await?
    {
        report.push(match sign_in {
            Ok(ready) => match authentik::link(hub, &mut service, &ready).await {
                Ok(_) => format!("It signs in through {} once both are up.", ready.name),
                Err(error) => format!("Not linked to Authentik: {error}"),
            },
            Err(reason) => format!("It uses its own login. {reason}"),
        });
    }
    if let Some((hostname, proxy)) = domain {
        let published = port_pairs::published_by(&service).await?.unwrap_or_default();
        let route = Attachment {
            hostname,
            protocol: Protocol::Http,
            scope: proxies::scope_for(hostname),
            port: i64::from(web_port),
            container_port: port_pairs::container_behind(&published, i64::from(web_port), Protocol::Http),
            public_port: None,
            srv_service: None,
            proxied: false,
            managed: false,
            middlewares: &[],
            guard: None,
        };
        report.push(
            proxies::attach(hub, proxies::Target::Service(&service), proxy, route)
                .await?
                .0,
        );
    }

    Ok(CreatedApp { service, report })
}

/// Apps live apart from the user's own projects, in one project made on the first install.
pub async fn apps_project() -> laravel::Result<Project> {
    match Project::query().filter(Project::name.eq(APPS_PROJECT)).first().await? {
        Some(project) => Ok(project),
        None => {
            create!(Project {
                name: APPS_PROJECT,
                backup_enabled: DEFAULTS.enabled,
                backup_schedule: DEFAULTS.schedule,
                backup_hour: DEFAULTS.hour,
                backup_keep: DEFAULTS.keep,
            })
            .await
        }
    }
}

/// The name is all the hub knows that project by.
pub const APPS_PROJECT: &str = "Installed apps";

/// The app's name, numbered when the project already has a service called that.
pub async fn unique_name(project: &Project, base: &str) -> laravel::Result<String> {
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
