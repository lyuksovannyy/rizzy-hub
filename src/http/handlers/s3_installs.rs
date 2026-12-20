use hub_ops::garage::{self, Garage};
use laravel::config::Section;
use laravel::inertia;
use laravel::model::create;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::http::handlers::{s3_destination_checks, s3_destinations};
use crate::models::{S3Destination, Server};

#[laravel::input]
#[validate(authenticated)]
pub struct NewInstall {
    #[validate(required, max_length(32), regex("^[a-z0-9][a-z0-9-]*$"))]
    pub name: String,
    #[validate(required, min_value(1024), max_value(65535))]
    pub port: i64,
    #[validate(required, min_length(3), max_length(63), regex("^[a-z0-9][a-z0-9-]*[a-z0-9]$"))]
    pub bucket: String,
}

/// Installs a single-node Garage S3 on the server and adds it as the last destination. It
/// listens on the server's WireGuard address only, so it is never exposed on the server's LAN
/// or the internet.
pub async fn store(hub: Section<Hub>, server: Server, Valid(form): Valid<NewInstall>) -> laravel::Result<Redirect> {
    if let Some(refusal) = server.podman_only("The one-click S3") {
        inertia::flash("error", refusal)?;
        return Ok(Redirect::back());
    }
    let port = u16::try_from(form.port).map_err(|_| laravel::abort(422))?;
    let bind = server.wireguard_ip();
    let garage =
        Garage::new(&form.name, port, &form.bucket, bind).map_err(|error| laravel::Error::msg(error.to_string()))?;

    if let Err(error) = garage.install(&server.ssh(&hub)).await {
        inertia::flash("error", error.to_string())?;
        return Ok(Redirect::back());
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

    Ok(redirect!(s3_destinations::index))
}

fn endpoint_host(server: &Server, bind: Option<std::net::Ipv4Addr>) -> String {
    match bind {
        Some(ip) => ip.to_string(),
        None if server.host.contains(':') => format!("[{}]", server.host),
        None => server.host.clone(),
    }
}
