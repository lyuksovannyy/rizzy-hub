use std::collections::HashMap;

use hub_ops::garage;
use laravel::db::{self, col, values};
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::{Value, json};

use crate::models::{DatabaseBackup, HubBackup, S3Destination, Server, endpoint_host};
use crate::support::{backups, looks};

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
    let destinations = S3Destination::by_priority().await?;
    let only_copies = only_copies(&destinations).await?;
    let destinations: Vec<_> = destinations
        .iter()
        .map(|destination| {
            let mut row = row(destination, &servers);
            row["only_copies"] = json!(only_copies.get(&destination.id).copied().unwrap_or_default());
            row
        })
        .collect();

    Ok(inertia::render(
        "S3/Index",
        props! { destinations, this_machine => looks::this_machine().await? },
    ))
}

/// How many good backups each destination alone holds, by its id: of services, databases and the hub.
pub(super) async fn only_copies(destinations: &[S3Destination]) -> laravel::Result<HashMap<u64, usize>> {
    let copies: Vec<(u64, u64)> = db::table("backup_copies")
        .select(["backup_id", "s3_destination_id"])
        .filter(col("status").eq("succeeded"))
        .get()
        .await?;
    let mut holders: HashMap<u64, Vec<u64>> = HashMap::new();
    for (backup, destination) in copies {
        holders.entry(backup).or_default().push(destination);
    }

    // These note the names of the destinations they are on.
    let databases = DatabaseBackup::query()
        .filter(DatabaseBackup::status.eq("succeeded"))
        .pluck(DatabaseBackup::stored_on)
        .await?;
    let hub = HubBackup::query()
        .filter(HubBackup::status.eq("succeeded"))
        .pluck(HubBackup::stored_on)
        .await?;
    let named = databases.into_iter().chain(hub).map(|stored_on| {
        destinations
            .iter()
            .filter(|destination| {
                stored_on
                    .as_deref()
                    .is_some_and(|on| on.lines().any(|name| name == destination.name))
            })
            .map(|destination| destination.id)
            .collect::<Vec<_>>()
    });

    let mut only = HashMap::new();
    for holders in holders.into_values().chain(named) {
        if let [destination] = holders[..] {
            *only.entry(destination).or_default() += 1;
        }
    }

    Ok(only)
}

/// A destination as the list shows it, with the machine out of `servers` it runs on.
fn row(destination: &S3Destination, servers: &[Server]) -> Value {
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
        "garage": server.is_some() && destination.region == garage::REGION,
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
        "server": server.map(looks::machine),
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

    let before = destination.name.clone();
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
    if before != destination.name {
        rename_in("database_backups", &before, &destination.name).await?;
        rename_in("hub_backups", &before, &destination.name).await?;
    }

    Ok(Redirect::back())
}

/// These backups name the destinations they are on. Under an old name one would pass for removed,
/// and its backups for lost.
async fn rename_in(table: &'static str, from: &str, to: &str) -> laravel::Result<()> {
    let rows: Vec<(u64, Option<String>, Option<String>)> = db::table(table)
        .select(["id", "stored_on", "missed"])
        .filter(col("stored_on").contains(from) | col("missed").contains(from))
        .get()
        .await?;
    let renamed = |text: Option<String>, line: &dyn Fn(&str) -> String| {
        text.map(|text| text.lines().map(line).collect::<Vec<_>>().join("\n"))
    };
    for (id, stored_on, missed) in rows {
        let on = renamed(stored_on, &|name| if name == from { to } else { name }.to_owned());
        let missed = renamed(missed, &|why| match backups::is_no_copy_on(from, why) {
            true => format!("{to}{}", &why[from.len()..]),
            false => why.to_owned(),
        });
        db::table(table)
            .filter(col("id").eq(id))
            .update(values! { stored_on: on, missed: missed })
            .await?;
    }

    Ok(())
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
