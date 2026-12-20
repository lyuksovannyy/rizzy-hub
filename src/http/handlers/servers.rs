use laravel::config::Section;
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::config::hub::Hub;
use crate::models::{Backup, Database, DatabaseBackup, Proxy, Server, Service, ServiceDomain};
use crate::support::network;

#[laravel::input]
#[validate(authenticated)]
pub struct ServerForm {
    #[validate(required, max_length(100))]
    pub name: String,
    #[validate(required, max_length(255), regex("^[A-Za-z0-9][A-Za-z0-9._:-]*$"))]
    pub host: String,
    #[validate(min_value(1), max_value(65535))]
    pub port: Option<i64>,
    #[validate(required, max_length(32), regex("^[a-z_][a-z0-9_-]*$"))]
    pub username: String,
    /// `podman` when left out.
    #[validate(one_of("podman", "docker"))]
    pub runtime: Option<String>,
}

pub async fn index() -> laravel::Result<Page> {
    let servers = Server::query().order_by(Server::name.asc()).get().await?;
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
pub async fn store(hub: Section<Hub>, Valid(form): Valid<ServerForm>) -> laravel::Result<Redirect> {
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
    let gateway = network::gateway().await?;
    let bootstrap = hub_ops::wireguard::bootstrap_command(&server.username);
    let bootstrap_script = hub_ops::wireguard::bootstrap_script();
    let restorable = restorable(&server).await?;
    let proxy = Proxy::query().filter(Proxy::server_id.eq(server.id)).first().await?;

    Ok(inertia::render(
        "Servers/Show",
        props! { server, preflight, gateway, bootstrap, bootstrapScript => bootstrap_script, proxy, restorable },
    ))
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
    Valid(form): Valid<ServerForm>,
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
        name: &form.name,
        host: &form.host,
        port,
        username: &form.username,
        runtime: &runtime,
    })
    .await?;

    if switched {
        update!(server {
            status: "new",
            preflight: None::<String>,
        })
        .await?;
        inertia::flash("toast", "Runtime changed. Check the server again.")?;
    }
    if moved {
        update!(server { status: "new" }).await?;
        inertia::flash(
            "toast",
            "Repointed. Authorize the hub's key on the new machine, then check it and connect WireGuard.",
        )?;
    }

    Ok(Redirect::back())
}

pub async fn destroy(hub: Section<Hub>, server: Server) -> laravel::Result<Redirect> {
    let in_use = in_use(&server).await?;
    if in_use {
        inertia::flash(
            "error",
            "Services or databases are deployed on this server. Remove them first.",
        )?;
        return Ok(Redirect::back());
    }

    if Proxy::query().filter(Proxy::server_id.eq(server.id)).exists().await? {
        inertia::flash("error", "A reverse proxy runs on this server. Remove it first.")?;
        return Ok(Redirect::back());
    }

    if server.local && local_services_have_domains().await? {
        inertia::flash(
            "error",
            "Domains route to services on this machine over WireGuard. Remove those domains first.",
        )?;
        return Ok(Redirect::back());
    }

    let _ = hub_ops::wireguard::remove(&server.ssh(&hub)).await;

    let key = Server::key_path(&hub, server.id);
    let _ = tokio::fs::remove_file(&key).await;
    let _ = tokio::fs::remove_file(key.with_extension("pub")).await;
    let _ = tokio::fs::remove_file(Server::wireguard_key_path(&hub, server.id)).await;

    let was_gateway = server.wg_gateway;
    server.delete().await?;

    if let Some(gateway) = network::gateway().await?
        && !was_gateway
    {
        let _ = network::apply(&hub, &gateway, &gateway).await;
    }

    Ok(redirect!(index))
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
