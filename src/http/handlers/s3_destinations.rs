use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::{Value, json};

use crate::models::{S3Destination, Server, endpoint_host};

#[laravel::input]
#[validate(authenticated)]
pub struct DestinationForm {
    #[validate(required, max_length(100))]
    pub name: String,
    #[validate(
        required,
        url.message("Enter the whole address, like https://s3.example.com."),
        max_length(255)
    )]
    pub endpoint: String,
    #[validate(
        max_length(64),
        regex("^[a-z0-9-]*$").message("Use lowercase letters, digits and dashes, like eu-central-1.")
    )]
    pub region: Option<String>,
    #[validate(
        required,
        regex("^[a-z0-9][a-z0-9.-]{1,61}[a-z0-9]$")
            .message("Use 3 to 63 lowercase letters, digits, dots and dashes, like my-backups.")
    )]
    pub bucket: String,
    #[validate(required, max_length(255))]
    pub access_key: String,
    /// Required when adding; left empty on edit to keep the stored secret.
    #[validate(max_length(255))]
    pub secret_key: Option<String>,
    #[serde(default)]
    pub path_style: bool,
}

pub async fn index() -> laravel::Result<Page> {
    let servers = Server::query().order_by(Server::name.asc()).get().await?;
    let destinations: Vec<_> = S3Destination::by_priority()
        .await?
        .iter()
        .map(|destination| row(destination, &servers))
        .collect();
    let servers: Vec<_> = servers
        .iter()
        .map(|server| json!({ "uuid": server.uuid, "name": server.name, "host": server.host, "runtime": server.runtime, "status": server.status }))
        .collect();

    Ok(inertia::render("S3/Index", props! { destinations, servers }))
}

/// A destination as the lists show it, with the machine out of `servers` it runs on.
pub fn row(destination: &S3Destination, servers: &[Server]) -> Value {
    let server = servers.iter().find(|server| destination.is_on(Some(server)));
    let warning = match server {
        Some(server) => Some(format!(
            "Runs on {}. Backups of apps on {} stored here die with that machine; add a second destination elsewhere.",
            server.name, server.name
        )),
        None if destination.is_on(None) => Some(
            "Runs on the hub's own machine. If that disk dies, these backups die with it; add a second destination elsewhere.".to_owned(),
        ),
        None => None,
    };

    json!({
        "uuid": destination.uuid,
        "name": destination.name,
        "endpoint": destination.endpoint,
        "region": destination.region,
        "bucket": destination.bucket,
        "access_key": destination.access_key,
        "path_style": destination.path_style,
        "status": destination.status,
        "status_detail": destination.status_detail,
        "checked_at": destination.checked_at,
        "created_at": destination.created_at,
        "server": server.map(|server| json!({ "uuid": server.uuid, "name": server.name })),
        "warning": warning,
    })
}

pub async fn store(Valid(form): Valid<DestinationForm>) -> laravel::Result<Redirect> {
    let secret_key = form.secret_key.as_deref().unwrap_or_default();
    if secret_key.is_empty() {
        invalid!(secret_key => "The secret key is required.");
    }
    let priority = S3Destination::by_priority()
        .await?
        .last()
        .map_or(0, |last| last.priority + 1);
    let server_id = server_at(&form.endpoint).await?;

    create!(S3Destination {
        name: &form.name,
        endpoint: form.endpoint.trim_end_matches('/'),
        region: region(&form),
        bucket: &form.bucket,
        access_key: &form.access_key,
        secret_key,
        path_style: form.path_style,
        priority,
        server_id,
    })
    .await?;

    Ok(Redirect::back())
}

pub async fn update(mut destination: S3Destination, Valid(form): Valid<DestinationForm>) -> laravel::Result<Redirect> {
    // The server may go by another address since, but only an endpoint that stayed is still on it.
    let stayed = endpoint_host(&form.endpoint) == endpoint_host(&destination.endpoint);
    let server_id = server_at(&form.endpoint)
        .await?
        .or(destination.server_id.filter(|_| stayed));

    update!(destination {
        name: &form.name,
        endpoint: form.endpoint.trim_end_matches('/'),
        region: region(&form),
        bucket: &form.bucket,
        access_key: &form.access_key,
        path_style: form.path_style,
        server_id,
        status: "new",
        status_detail: None::<String>,
    })
    .await?;

    if let Some(secret_key) = form.secret_key.as_deref().filter(|s| !s.is_empty()) {
        update!(destination { secret_key }).await?;
    }

    Ok(Redirect::back())
}

/// Only the hub's record goes; the bucket and anything in it stay where they are.
pub async fn destroy(destination: S3Destination) -> laravel::Result<Redirect> {
    destination.delete().await?;

    Ok(Redirect::back())
}

fn region(form: &DestinationForm) -> &str {
    form.region.as_deref().filter(|r| !r.is_empty()).unwrap_or("us-east-1")
}

/// Links a hand-entered endpoint to a managed server with the same address.
async fn server_at(endpoint: &str) -> laravel::Result<Option<u64>> {
    let Some(host) = endpoint_host(endpoint) else {
        return Ok(None);
    };

    let server = Server::query()
        .filter(Server::host.eq(host) | Server::wg_address.eq(host))
        .first()
        .await?;

    Ok(server.map(|s| s.id))
}
