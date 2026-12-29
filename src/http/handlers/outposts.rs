use hub_ops::Runtime;
use laravel::config::Section;
use laravel::db;
use laravel::inertia;
use laravel::model::create;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::invalid;
use serde::Serialize;

use crate::config::hub::Hub;
use crate::http::handlers::app_installs;
use crate::http::handlers::apps::{self, Host};
use crate::models::{
    AppInstall, Deployment, InstallRole, Outpost, OutpostState, Proxy, Server, Service, ServiceDomain,
};
use crate::support::deploys::{self, Action};
use crate::support::outposts::{self, OUTPOST};
use crate::support::{authentik, catalog, guards};

#[laravel::input]
#[validate(authenticated)]
pub struct NewOutposts {
    /// `local`, or a server's UUID, for each.
    #[validate(required)]
    pub servers: Vec<String>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct Removal {
    /// Only takes it out of the hub and Authentik, for a server that is gone.
    #[serde(default)]
    pub forget: bool,
}

/// Adds an outpost of this Authentik to each of the servers, as an ordinary service in the
/// project of installed apps. Its first deploy makes it known to Authentik. A server that can't take
/// one refuses all.
pub async fn store(hub: Section<Hub>, service: Service, Valid(form): Valid<NewOutposts>) -> laravel::Result<Redirect> {
    if !authentik::is_authentik(&service) {
        laravel::abort!(404);
    }
    if let Some(reason) = outposts::blocked(&service).await? {
        invalid!(servers => reason);
    }
    let mut servers: Vec<Server> = Vec::new();
    for key in &form.servers {
        let server = match key.as_str() {
            "local" => Server::this_machine().await?,
            uuid => Server::by_uuid(uuid).await?,
        };
        if let Some(reason) = outposts::unfit(&service, server.as_ref()).await? {
            invalid!(servers => reason);
        }
        let Some(server) = server else {
            invalid!(servers => "Pick a server.");
        };
        if !servers.iter().any(|picked| picked.id == server.id) {
            servers.push(server);
        }
    }

    let mut created = Vec::new();
    for server in &servers {
        match create(&service, server).await {
            // At once: whatever goes wrong with the next server, this one isn't left without a deploy.
            Ok(outpost) => {
                deploys::start(&outpost, Action::Deploy, Hub::clone(&hub)).await?;
                created.push(outpost);
            }
            // Another request put one there since the check above...
            Err(error) if db::is_unique_violation(&error) => {}
            Err(error) => return Err(error),
        }
    }
    inertia::flash(
        "toast",
        match created.as_slice() {
            [] => "These servers have an outpost already.".to_owned(),
            [one] => format!("Installing {}.", one.name),
            several => format!("Installing {} outposts.", several.len()),
        },
    )?;

    Ok(Redirect::back())
}

async fn create(core: &Service, server: &Server) -> laravel::Result<Service> {
    let server_id = server.placement();
    let _turn = catalog::next_install().await;

    db::transaction_with_attempts(catalog::INSTALL_ATTEMPTS, async |_| {
        catalog::take_turn().await?;
        let placement = match catalog::place(&OUTPOST, server_id, Some(server), None).await? {
            Ok(placement) => placement,
            Err(reason) => invalid!(servers => reason),
        };
        let project = app_installs::apps_project().await?;
        let name = app_installs::unique_name(&project, &format!("Outpost on {}", server.name)).await?;
        let service = create!(Service {
            project: &project,
            server_id,
            name: &name,
            app_name: Service::app_name_for(&name),
            compose: OUTPOST.compose,
            env: Some(format!("BIND_IP={}\nPORT={}\n", placement.bind_ip, placement.web_port)),
            // It holds nothing of its own, whatever its project says.
            backup_enabled: false,
        })
        .await?;
        let parent = AppInstall::query()
            .filter(AppInstall::service_id.eq(core.id))
            .first()
            .await?;
        create!(AppInstall {
            service: &service,
            app_key: "authentik",
            role: InstallRole::Outpost,
            parent_id: parent.map(|parent| parent.id),
        })
        .await?;
        create!(Outpost {
            service: &service,
            server: server,
            authentik_id: core.id,
            state: OutpostState::Installing,
        })
        .await?;

        Ok(service)
    })
    .await
}

/// Removes an outpost once what it guards is back at Authentik itself. An outpost whose server
/// is gone can only be taken out of the hub: the domains there stay closed.
pub async fn destroy(hub: Section<Hub>, outpost: Outpost, Valid(form): Valid<Removal>) -> laravel::Result<Redirect> {
    let service = Service::find_or_fail(outpost.service_id).await?;
    if form.forget {
        if deploys::busy(&service).await? {
            inertia::flash("error", deploys::busy_message(&service).await?)?;
            return Ok(Redirect::back());
        }
        let name = service.name.clone();
        outposts::delete_service(&hub, service).await?;
        inertia::flash("toast", format!("{name} is out of the hub."))?;
        return Ok(Redirect::back());
    }

    let removal = Action::Remove { volumes: true };
    match deploys::start_if_free(&service, removal, Hub::clone(&hub)).await? {
        Some(_) => inertia::flash("toast", format!("Removing {}…", service.name))?,
        None => inertia::flash("error", deploys::busy_message(&service).await?)?,
    }

    Ok(Redirect::back())
}

/// The outposts there are, and where one could be added.
#[derive(Serialize)]
pub struct Overview {
    /// The Authentik they belong to.
    core: Uuid,
    /// Its name and machine, for what the page says about it.
    core_name: String,
    /// Why none can be added.
    blocked: Option<String>,
    hosts: Vec<Host>,
    rows: Vec<Row>,
}

#[derive(Serialize)]
struct Row {
    #[serde(flatten)]
    outpost: Outpost,
    /// What the page shows: the outpost's own state, or how its deploy went.
    status: &'static str,
    /// Why it isn't running.
    reason: Option<String>,
    service: Uuid,
    name: String,
    server: apps::Machine,
    /// The hostnames whose visitors it asks to sign in.
    guards: Vec<String>,
    /// The ones it is about to take over.
    expects: Vec<String>,
}

/// `None` without an Authentik.
pub async fn overview() -> laravel::Result<Option<Overview>> {
    let Some(core) = authentik::installs().await?.into_iter().next() else {
        return Ok(None);
    };
    let mut servers = vec![Server::this_machine().await?];
    servers.extend(Server::placeable().await?.into_iter().map(Some));
    let mut hosts = Vec::new();
    for server in &servers {
        let reason = outposts::unfit(&core, server.as_ref()).await?;
        let note = match server {
            Some(server) if reason.is_none() => note_on(server).await?,
            _ => None,
        };
        hosts.push(Host {
            machine: apps::machine(server.as_ref()),
            reason,
            note,
        });
    }
    let mut rows = Vec::new();
    for outpost in Outpost::of(&core).await? {
        rows.push(row(outpost).await?);
    }

    Ok(Some(Overview {
        core: core.uuid,
        blocked: outposts::blocked(&core).await?,
        core_name: core.name,
        hosts,
        rows,
    }))
}

/// What an outpost there wouldn't do yet.
async fn note_on(server: &Server) -> laravel::Result<Option<String>> {
    let has_proxy = Proxy::query().filter(Proxy::server_id.eq(server.id)).exists().await?;

    Ok((!has_proxy).then(|| match server.runtime_kind() {
        Runtime::Docker => "It runs Docker, so no proxy of the hub can run there to ask it.".to_owned(),
        Runtime::Podman => "It has no proxy yet, and only the proxy beside an outpost asks it.".to_owned(),
    }))
}

async fn row(outpost: Outpost) -> laravel::Result<Row> {
    let service = Service::find_or_fail(outpost.service_id).await?;
    let server = Server::find_or_fail(outpost.server_id).await?;
    let latest = Deployment::query()
        .filter(Deployment::service_id.eq(service.id))
        .order_by(Deployment::id.desc())
        .first()
        .await?;
    let active = latest.as_ref().filter(|latest| latest.is_active());
    let status = match (outpost.state, active.map(|latest| latest.action.as_str())) {
        (_, Some("remove")) | (OutpostState::Removing, _) => "removing",
        (OutpostState::Installing, None) => match service.status.as_str() {
            "failed" => "failed",
            // Its deploy was cancelled, or the hub stopped before starting one.
            "new" => "new",
            "stopped" => "stopped",
            _ if outposts::is_silent(&outpost, &service).await? => "unreachable",
            _ => "installing",
        },
        (OutpostState::Installing, _) => "installing",
        (_, Some("deploy")) if service.status == "updating" => "updating",
        (_, Some("deploy")) => "deploying",
        (OutpostState::Running, _) => "running",
        (OutpostState::Unreachable, _) if service.status == "stopped" => "stopped",
        (OutpostState::Unreachable, _) => "unreachable",
    };
    // Also after a removal that failed: the reason stays until the next operation.
    let failure = latest
        .filter(|latest| match latest.status.as_str() {
            "failed" => status != "removing",
            "cancelled" => ["new", "failed"].contains(&status),
            _ => false,
        })
        .and_then(|latest| apps::failure_in(latest.log.as_deref()?));
    let guards = outposts::guarded_by(&service).await?;
    let mut expects = Vec::new();
    if outpost.is_in_use() {
        for proxy in Proxy::query().filter(Proxy::server_id.eq(server.id)).get().await? {
            let domains = ServiceDomain::query()
                .filter(ServiceDomain::proxy_id.eq(proxy.id))
                .filter(ServiceDomain::authentik_id.eq(outpost.authentik_id))
                .order_by(ServiceDomain::hostname.asc())
                .get()
                .await?;
            for domain in domains {
                if domain.guarded_by_id != Some(service.id) && guards::keeper_of(&domain).await? == Some(service.id) {
                    expects.push(domain.hostname);
                }
            }
        }
    }

    Ok(Row {
        status,
        reason: failure.or_else(|| match status {
            "unreachable" if outpost.answered_at.is_none() => Some(format!(
                "It never answered since it was deployed. It has to reach Authentik at {}. Nothing asks it until it answers, and the hub looks again every minute.",
                service.variables().remove("AUTHENTIK_URL").unwrap_or_default()
            )),
            "unreachable" => Some(format!(
                "It doesn't answer on {}. The hub looks again every minute.",
                server.name
            )),
            _ => None,
        }),
        service: service.uuid,
        name: service.name,
        server: apps::machine(Some(&server)),
        guards,
        expects,
        outpost,
    })
}
