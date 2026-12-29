use hub_ops::garage::{self, Garage};
use hub_ops::proxy::{Bind, Protocol};
use laravel::config::Section;
use laravel::inertia;
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::config::hub::Hub;
use crate::http::handlers::s3_destination_checks;
use crate::models::{S3Destination, Server};
use crate::support::catalog::{self, GARAGE};
use crate::support::proxy_ports::{self, Finding, Listener};

#[laravel::input]
#[validate(authenticated)]
pub struct NewGarage {
    /// `local`, or a server's UUID.
    #[validate(required, max_length(36))]
    pub server: String,
    #[validate(
        required,
        max_length(32),
        regex("^[a-z0-9][a-z0-9-]*$").message("Use lowercase letters, digits and dashes, like s3.")
    )]
    pub name: String,
    #[validate(required, min_value(1024), max_value(65535))]
    pub port: i64,
    #[validate(
        required,
        min_length(3),
        max_length(63),
        regex("^[a-z0-9][a-z0-9-]*[a-z0-9]$").message("Use lowercase letters, digits and dashes, like my-backups.")
    )]
    pub bucket: String,
}

#[laravel::input]
#[validate(authenticated)]
pub struct RemovedGarage {
    /// Also delete the bucket, with every backup in it.
    #[serde(default)]
    pub data: bool,
}

/// Installs a single-node Garage S3 on the server and adds it as the last destination. It
/// listens on the server's WireGuard address only, so it is never exposed on the server's LAN
/// or the internet.
pub async fn store(hub: Section<Hub>, Valid(form): Valid<NewGarage>) -> laravel::Result<Redirect> {
    let server = match form.server.as_str() {
        "local" => Server::this_machine().await?,
        uuid => Server::by_uuid(uuid).await?,
    };
    if let Some(reason) = catalog::unfit(&GARAGE, server.as_ref()) {
        invalid!(server => reason);
    }
    let Some(server) = server else {
        invalid!(server => "Pick a server.");
    };
    if catalog::garages().await?.iter().any(|(_, on)| on.id == server.id) {
        invalid!(server => format!("Garage is already on {}.", server.name));
    }
    let port = u16::try_from(form.port).map_err(|_| laravel::abort(422))?;
    let bind = server.wireguard_ip();
    let garage =
        Garage::new(&form.name, port, &form.bucket, bind).map_err(|error| laravel::Error::msg(error.to_string()))?;

    let binds = [bind.map_or(Bind::Everywhere, Bind::Address)];
    let found = proxy_ports::finding_for_listener(&server, Listener::Garage, Protocol::Tcp, port, &binds).await?;
    if let Some(finding) = found.filter(Finding::is_error) {
        invalid!(port => finding.message);
    }

    if let Err(error) = garage.install(&server.ssh(&hub)).await {
        invalid!(server => error.to_string());
    }

    let priority = S3Destination::by_priority()
        .await?
        .last()
        .map_or(0, |last| last.priority + 1);
    let destination = create!(S3Destination {
        name: format!("{} on {}", garage.name, server.name),
        endpoint: format!("http://{}:{}", endpoint_host(&server, bind), garage.port),
        region: garage::REGION,
        bucket: &garage.bucket,
        access_key: &garage.access_key,
        secret_key: &garage.secret_key,
        path_style: true,
        priority,
        server_id: Some(server.id),
    })
    .await?;

    s3_destination_checks::check(destination).await?;

    Ok(Redirect::back())
}

/// Stops the Garage, takes it off its server and drops its destination.
pub async fn destroy(
    hub: Section<Hub>,
    destination: S3Destination,
    Valid(form): Valid<RemovedGarage>,
) -> laravel::Result<Redirect> {
    let Some((garage, server)) = catalog::garages()
        .await?
        .into_iter()
        .find(|(garage, _)| garage.id == destination.id)
    else {
        invalid!(server => "This is no Garage on one of the hub's servers.");
    };

    let kept = match garage::uninstall(&server.ssh(&hub), &garage.access_key, form.data).await {
        Ok(kept) => kept,
        Err(error) => invalid!(server => error.to_string()),
    };
    garage.delete().await?;
    inertia::flash(
        "toast",
        match kept {
            Some(directory) => format!("Garage is off {}. Its files are in {directory}.", server.name),
            None => format!("Garage and its files are off {}.", server.name),
        },
    )?;

    Ok(Redirect::back())
}

fn endpoint_host(server: &Server, bind: Option<std::net::Ipv4Addr>) -> String {
    match bind {
        Some(ip) => ip.to_string(),
        None if server.host.contains(':') => format!("[{}]", server.host),
        None => server.host.clone(),
    }
}
