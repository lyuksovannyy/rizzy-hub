use std::collections::BTreeMap;

use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::invalid;

use crate::models::{S3Destination, Server, endpoint_host};

#[laravel::input]
#[validate(authenticated)]
pub struct DestinationForm {
    #[validate(required, max_length(100))]
    pub name: String,
    #[validate(required, url, max_length(255))]
    pub endpoint: String,
    #[validate(max_length(64), regex("^[a-z0-9-]*$"))]
    pub region: Option<String>,
    #[validate(required, regex("^[a-z0-9][a-z0-9.-]{1,61}[a-z0-9]$"))]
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
    let destinations = S3Destination::by_priority().await?;
    let servers = Server::query().order_by(Server::name.asc()).get().await?;
    let warnings = same_machine_warnings(&destinations, &servers);

    Ok(inertia::render("S3/Index", props! { destinations, servers, warnings }))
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

    Ok(redirect!(index))
}

pub async fn edit(destination: S3Destination) -> Page {
    inertia::render("S3/Edit", props! { destination })
}

pub async fn update(mut destination: S3Destination, Valid(form): Valid<DestinationForm>) -> laravel::Result<Redirect> {
    let server_id = server_at(&form.endpoint).await?.or(destination.server_id);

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

    Ok(redirect!(index))
}

/// Only the hub's record goes; the bucket and anything in it stay where they are.
pub async fn destroy(destination: S3Destination) -> laravel::Result<Redirect> {
    destination.delete().await?;

    Ok(redirect!(index))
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

fn same_machine_warnings(destinations: &[S3Destination], servers: &[Server]) -> BTreeMap<Uuid, String> {
    destinations
        .iter()
        .filter_map(|destination| {
            let warning = if let Some(server) = servers.iter().find(|s| destination.is_on(Some(s))) {
                format!(
                    "Runs on {}. Backups of apps on {} stored here die with that machine; add a second destination elsewhere.",
                    server.name, server.name
                )
            } else if destination.is_on(None) {
                "Runs on the hub's own machine. If that disk dies, these backups die with it; add a second destination elsewhere.".to_owned()
            } else {
                return None;
            };

            Some((destination.uuid, warning))
        })
        .collect()
}
