use std::collections::HashMap;

use hub_ops::host::Usage;
use laravel::config::Section;
use laravel::db::{self, col};
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::validation::invalid;
use serde_json::{Value, json};

use crate::config::hub::Hub;
use crate::models::{
    Backup, Database, DatabaseBackup, Outpost, Project, Proxy, S3Destination, Server, ServerSample, Service,
    ServiceDomain,
};
use crate::support::displays;
use crate::support::live_status::LiveStatuses;
use crate::support::looks::{self, AppIcons};
use crate::support::{network, removals};

#[laravel::input]
#[validate(authenticated)]
pub struct NewServer {
    #[validate(required, max_length(100))]
    pub name: String,
    #[validate(
        required,
        max_length(255),
        regex("^[A-Za-z0-9][A-Za-z0-9._:-]*$")
            .message("Enter an IP address or a hostname, like 192.168.1.20 or nas.example.com."),
        label = "real address"
    )]
    pub host: String,
    #[validate(min_value(1), max_value(65535), label = "SSH port")]
    pub port: Option<i64>,
    #[validate(
        required,
        max_length(32),
        regex("^[a-z_][a-z0-9_-]*$")
            .message("Enter the Linux account name, like rizzy: small letters, digits, dashes and underscores."),
        label = "SSH user"
    )]
    pub username: String,
    /// `podman` when left out.
    #[validate(one_of("podman", "docker"))]
    pub runtime: Option<String>,
}

/// How the hub reaches a server. Its name is changed in `server_details` and nowhere else.
#[laravel::input]
#[validate(authenticated)]
pub struct Connection {
    #[validate(
        required,
        max_length(255),
        regex("^[A-Za-z0-9][A-Za-z0-9._:-]*$")
            .message("Enter an IP address or a hostname, like 192.168.1.20 or nas.example.com."),
        label = "real address"
    )]
    pub host: String,
    #[validate(min_value(1), max_value(65535), label = "SSH port")]
    pub port: Option<i64>,
    #[validate(
        required,
        max_length(32),
        regex("^[a-z_][a-z0-9_-]*$")
            .message("Enter the Linux account name, like rizzy: small letters, digits, dashes and underscores."),
        label = "SSH user"
    )]
    pub username: String,
    /// Unchanged when left out.
    #[validate(one_of("podman", "docker"))]
    pub runtime: Option<String>,
}

pub async fn index() -> laravel::Result<Page> {
    // What runs on the hub's own machine has no server, so it is counted under `None`...
    let mut hosted: HashMap<Option<u64>, usize> = HashMap::new();
    let services = db::table("services").pluck::<Option<u64>>("server_id").await?;
    let databases = Database::query()
        .filter(Database::service_id.is_null())
        .pluck(Database::server_id)
        .await?;
    for server_id in services.into_iter().chain(databases) {
        *hosted.entry(server_id).or_default() += 1;
    }
    let proxies = Proxy::query().pluck(Proxy::server_id).await?;
    let mut servers = Vec::new();
    for server in Server::query().order_by(Server::name.asc()).get().await? {
        servers.push(json!({
            "uuid": server.uuid,
            "name": server.name,
            "host": server.host,
            "port": server.port,
            "username": server.username,
            "runtime": server.runtime,
            "status": server.status,
            "status_detail": server.status_detail,
            "checked_at": server.checked_at,
            "wg_address": server.wg_address,
            "wg_gateway": server.wg_gateway,
            "wg_endpoint": server.wg_endpoint,
            "local": server.local,
            "hosted": hosted.get(&server.placement()).copied().unwrap_or_default(),
            "proxy": proxies.contains(&server.id),
            "kept": why_kept(&server).await?,
            "sampled_at": server.sampled_at,
            "sample_error": server.sample_error,
            "cpu_percent": server.cpu_percent,
            "memory_used_bytes": server.memory_used_bytes,
            "memory_total_bytes": server.memory_total_bytes,
            "disk_used_bytes": server.disk_used_bytes,
            "disk_total_bytes": server.disk_total_bytes,
            "icon": server.icon,
            "color": server.color,
            "created_at": server.created_at,
        }));
    }
    let local_user = std::env::var("HUB_HOST_USER")
        .or_else(|_| std::env::var("USER"))
        .ok()
        .filter(|user| user != "root");

    Ok(inertia::render(
        "Servers/Index",
        props! { servers, localUser => local_user, localAddress => hub_ops::host::ssh_address() },
    ))
}

/// Adds a server with its own SSH key and its permanent WireGuard address and key; the person
/// then adds the public SSH key on the server.
pub async fn store(hub: Section<Hub>, Valid(form): Valid<NewServer>) -> laravel::Result<Redirect> {
    let mut server = create!(Server {
        name: &form.name,
        host: &form.host,
        port: form.port.unwrap_or(22),
        username: &form.username,
        public_key: "",
        runtime: form.runtime.as_deref().unwrap_or("podman"),
    })
    .await?;

    let public_key = hub_ops::generate_key(&Server::key_path(&hub, server.id))
        .await
        .map_err(|error| laravel::Error::msg(error.to_string()))?;
    update!(server { public_key }).await?;
    network::assign(&hub, &mut server).await?;

    Ok(redirect!(show, &server))
}

pub async fn show(server: Server) -> laravel::Result<Page> {
    let preflight = server.preflight_report();
    let gateway = network::gateway()
        .await?
        .map(|gateway| json!({ "uuid": gateway.uuid, "name": gateway.name, "endpoint": gateway.wg_endpoint.unwrap_or(gateway.host) }));
    let bootstrap = hub_ops::wireguard::bootstrap_command(&server.username);
    let bootstrap_script = hub_ops::wireguard::bootstrap_script();
    let restorable = restorable(&server).await?;
    let proxy = Proxy::query().filter(Proxy::server_id.eq(server.id)).first().await?;
    let proxy = proxy.map(|proxy| json!({ "uuid": proxy.uuid, "status": proxy.status }));
    let hosted = hosted(&server).await?;
    let looks = looks(&server).await?;
    let stores_backups = S3Destination::by_priority()
        .await?
        .iter()
        .any(|destination| destination.is_on(Some(&server)));
    let kept = why_kept(&server).await?;

    Ok(inertia::render(
        "Servers/Show",
        props! {
            server, preflight, gateway, bootstrap, bootstrapScript => bootstrap_script, proxy, restorable, hosted, looks,
            stores_backups, kept
        },
    ))
}

/// The last day as the health watch saw it, in percent. A look that got no answer has no figures.
async fn looks(server: &Server) -> laravel::Result<Vec<Value>> {
    let percent = |used: Option<i64>, total: Option<i64>| {
        let (used_bytes, total_bytes) = (used?, total?);
        Some(
            Usage {
                used_bytes,
                total_bytes,
            }
            .percent(),
        )
    };

    Ok(ServerSample::recent(server.placement(), 24)
        .await?
        .into_iter()
        .map(|sample| {
            json!({
                "at": sample.created_at,
                "cpu": sample.cpu_percent,
                "memory": percent(sample.memory_used_bytes, sample.memory_total_bytes),
                "disk": percent(sample.disk_used_bytes, sample.disk_total_bytes),
            })
        })
        .collect())
}

#[derive(db::FromRow)]
struct ServiceLine {
    id: u64,
    uuid: Uuid,
    name: String,
    status: String,
    project_id: u64,
    app_name: String,
    updated_at: Timestamp,
    icon: Option<String>,
    color: Option<String>,
}

/// A service or a database on a server. `known_as` is what its containers are known by.
struct HostedLine {
    uuid: Uuid,
    name: String,
    status: String,
    project_id: u64,
    known_as: String,
    updated_at: Timestamp,
    icon: Option<String>,
    color: Option<String>,
}

/// The services and the hub's own databases that run on this server, with their projects.
async fn hosted(server: &Server) -> laravel::Result<Vec<Value>> {
    let projects: HashMap<u64, Value> = Project::query()
        .get()
        .await?
        .into_iter()
        .map(|project| (project.id, looks::project(&project)))
        .collect();
    let here = match server.placement() {
        Some(id) => col("server_id").eq(id),
        None => col("server_id").is_null(),
    };
    let live = LiveStatuses::load().await?;
    let app_icons = AppIcons::load().await?;
    let services: Vec<ServiceLine> = db::table("services")
        .select([
            "id",
            "uuid",
            "name",
            "status",
            "project_id",
            "app_name",
            "updated_at",
            "icon",
            "color",
        ])
        .filter(here.clone())
        .get()
        .await?;
    let services = services.into_iter().map(|service| HostedLine {
        icon: app_icons.or_own(service.id, service.icon.as_deref()).map(str::to_owned),
        color: service.color,
        uuid: service.uuid,
        name: service.name,
        status: service.status,
        project_id: service.project_id,
        known_as: service.app_name,
        updated_at: service.updated_at,
    });
    let databases: Vec<(Uuid, String, String, String, u64, String, Timestamp)> = db::table("databases")
        .select([
            "uuid",
            "name",
            "engine",
            "status",
            "project_id",
            "container",
            "updated_at",
        ])
        .filter(here & col("service_id").is_null())
        .get()
        .await?;
    let databases =
        databases.into_iter().map(
            |(uuid, name, engine, status, project_id, known_as, updated_at)| HostedLine {
                uuid,
                name,
                status,
                project_id,
                known_as,
                updated_at,
                icon: hub_ops::Engine::from_key(&engine).map(displays::brand),
                color: None,
            },
        );

    let row = |kind: &'static str, line: HostedLine| {
        let shown = live.shown(server.placement(), &line.known_as, &line.status, line.updated_at);
        json!({
            "kind": kind,
            "uuid": line.uuid,
            "name": line.name,
            "icon": line.icon,
            "color": line.color,
            "status": shown.status,
            "seen": shown.seen,
            "project": projects.get(&line.project_id),
        })
    };

    Ok(services
        .map(|line| row("service", line))
        .chain(databases.map(|line| row("database", line)))
        .collect())
}

/// Names of the services and databases on this server that have a backup to restore.
async fn restorable(server: &Server) -> laravel::Result<Vec<String>> {
    let mut names = Vec::new();

    for service in Service::query().filter(Service::server_id.eq(server.id)).get().await? {
        if Backup::latest_restorable(service.id).await?.is_some() {
            names.push(service.name);
        }
    }
    for database in Database::query()
        .filter(Database::server_id.eq(server.id))
        .get()
        .await?
    {
        if database.is_managed() && DatabaseBackup::latest_restorable(database.id).await?.is_some() {
            names.push(database.name);
        }
    }

    Ok(names)
}

/// Repoints a server, typically at a replacement machine. Its WireGuard address and key stay,
/// so nothing that talks to it over the network changes...
pub async fn update(
    hub: Section<Hub>,
    mut server: Server,
    Valid(form): Valid<Connection>,
) -> laravel::Result<Redirect> {
    let port = form.port.unwrap_or(22);
    let moved = server.host != form.host || server.port != port;
    let runtime = form.runtime.as_deref().unwrap_or(&server.runtime).to_owned();
    let switched = runtime != server.runtime;

    if switched && server.local {
        invalid!(runtime => "The hub's own machine runs Podman; the installer set it up that way.");
    }
    if switched && (in_use(&server).await? || Proxy::query().filter(Proxy::server_id.eq(server.id)).exists().await?) {
        invalid!(runtime => "Remove the services, databases and proxy on this server first. What one runtime started, the other can't see.");
    }

    if moved {
        hub_ops::forget_host(&Server::known_hosts(&hub), &server.host, server.ssh_port())
            .await
            .map_err(|error| laravel::Error::msg(error.to_string()))?;
    }

    update!(server {
        host: &form.host,
        port,
        username: &form.username,
        runtime: &runtime,
    })
    .await?;

    if switched {
        update!(server {
            status: "new",
            status_detail: None::<String>,
            preflight: None::<String>,
        })
        .await?;
        inertia::flash("toast", "Runtime changed. Check the server again.")?;
    }
    if moved {
        // Everything found so far is about the machine that was there before...
        update!(server {
            status: "new",
            status_detail: None::<String>,
            preflight: None::<String>,
            checked_at: None::<Timestamp>,
            sampled_at: None::<Timestamp>,
            sample_error: None::<String>,
            cpu_percent: None::<i64>,
            memory_used_bytes: None::<i64>,
            memory_total_bytes: None::<i64>,
            disk_used_bytes: None::<i64>,
            disk_total_bytes: None::<i64>,
        })
        .await?;
        inertia::flash(
            "toast",
            "Repointed. Authorize the hub's key on the new machine, then check it and connect WireGuard.",
        )?;
    }

    Ok(Redirect::back())
}

pub async fn destroy(hub: Section<Hub>, server: Server, request: Request) -> laravel::Result<Redirect> {
    if let Some(reason) = why_kept(&server).await? {
        inertia::flash("error", reason)?;
        return Ok(Redirect::back());
    }

    let _ = hub_ops::wireguard::remove(&server.ssh(&hub)).await;

    let key = Server::key_path(&hub, server.id);
    let _ = tokio::fs::remove_file(&key).await;
    let _ = tokio::fs::remove_file(key.with_extension("pub")).await;
    let _ = tokio::fs::remove_file(Server::wireguard_key_path(&hub, server.id)).await;

    let was_gateway = server.wg_gateway;
    let uuid = server.uuid;
    server.delete().await?;

    if let Some(gateway) = network::gateway().await?
        && !was_gateway
    {
        let _ = network::apply(&hub, &gateway, &gateway).await;
    }

    Ok(removals::return_to(&request, uuid, redirect!(index)))
}

/// What stands in the way of removing this server, if anything does.
async fn why_kept(server: &Server) -> laravel::Result<Option<&'static str>> {
    let has_outpost = Outpost::query()
        .filter(Outpost::server_id.eq(server.id))
        .exists()
        .await?;

    // Services on the hub's own machine don't name its server, so this one is asked by itself.
    Ok(if has_outpost {
        Some("An outpost of Authentik runs on this server. Remove it on the Single sign-on page first.")
    } else if in_use(server).await? {
        Some("Services or databases are deployed on this server. Remove them first.")
    } else if Proxy::query().filter(Proxy::server_id.eq(server.id)).exists().await? {
        Some("A reverse proxy runs on this server. Remove it first.")
    } else if server.local && local_services_have_domains().await? {
        Some("Domains route to services on this machine over WireGuard. Remove those domains first.")
    } else {
        None
    })
}

async fn local_services_have_domains() -> laravel::Result<bool> {
    let local: Vec<u64> = Service::query()
        .filter(Service::server_id.is_null())
        .get()
        .await?
        .iter()
        .map(|service| service.id)
        .collect();

    Ok(!local.is_empty()
        && ServiceDomain::query()
            .filter(ServiceDomain::service_id.is_in(local))
            .exists()
            .await?)
}

async fn in_use(server: &Server) -> laravel::Result<bool> {
    Ok(Service::query()
        .filter(Service::server_id.eq(server.id))
        .exists()
        .await?
        || Database::query()
            .filter(Database::server_id.eq(server.id))
            .exists()
            .await?)
}
