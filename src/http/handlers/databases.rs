use laravel::config::Section;
use laravel::db::Json;
use laravel::inertia::{self, Page, props};
use laravel::model::update;
use laravel::prelude::*;
use serde_json::json;

use crate::config::hub::Hub;
use crate::http::handlers::dump_backups;
use crate::models::{Database, DatabaseBackup, Project, Server, Service};
use crate::support::database_backups;
use crate::support::databases::{self, Action};
use crate::support::lists::ListQuery;
use crate::support::live_status::{self, LiveStatuses};

#[laravel::input]
#[validate(authenticated)]
pub struct Removal {
    /// Also delete the data volume.
    #[serde(default)]
    pub volume: bool,
    /// Drop the database from the hub without touching its machine.
    #[serde(default)]
    pub forget: bool,
}

pub async fn show(hub: Section<Hub>, mut database: Database, asked: ListQuery) -> laravel::Result<Page> {
    databases::recover(&mut database).await?;
    let backing_up = database_backups::running(&database).await?;
    let project = Project::find_or_fail(database.project_id).await?;
    let server = Server::machine(database.server_id).await?;
    let service = match database.service_id {
        Some(id) => Some(Service::find_or_fail(id).await?),
        None => None,
    };
    let engine = json!({
        "key": database.kind().key(),
        "label": database.kind().label(),
        "image": database.kind().image(database.version.as_deref().unwrap_or("latest")),
    });
    let connections = connections(&database, server.as_ref());
    let destinations = dump_backups::destination_names().await?;
    let tz = hub.timezone();
    let timezone = tz.iana_name().unwrap_or("UTC").to_owned();
    let backups = DatabaseBackup::query().filter(DatabaseBackup::database_id.eq(database.id));
    let live = LiveStatuses::load().await?;
    let database = live_status::row(&database, live.of_database(&database));

    Ok(inertia::render(
        "Databases/Show",
        props! {
            database,
            project,
            server,
            service,
            engine,
            connections,
            backing_up,
            destinations,
            timezone,
            backups => inertia::lazy(async move || {
                dump_backups::page(&asked, "database-backups", "database_backups", backups, &tz).await
            }),
        },
    ))
}

pub async fn destroy(
    hub: Section<Hub>,
    mut database: Database,
    Valid(form): Valid<Removal>,
) -> laravel::Result<Redirect> {
    let project = Project::find_or_fail(database.project_id).await?;

    if form.forget || !database.is_managed() {
        stop_adopting(&database).await?;
        database.delete().await?;
        return Ok(redirect!(super::projects::show, &project));
    }
    if !databases::start(&mut database, Action::Remove { volume: form.volume }, Hub::clone(&hub)).await? {
        inertia::flash("error", "Wait for the running operation to finish.")?;
        return Ok(Redirect::back());
    }
    inertia::flash("toast", format!("Removing {}…", database.name))?;

    Ok(redirect!(super::projects::show, &project))
}

/// Remembers that the user no longer wants this Compose database managed, so the next save of
/// the file doesn't adopt it again.
async fn stop_adopting(database: &Database) -> laravel::Result<()> {
    let Some(mut service) = (match database.service_id {
        Some(id) => Service::find(id).await?,
        None => None,
    }) else {
        return Ok(());
    };
    let Some(name) = database.container.strip_prefix(&format!("{}-", service.app_name)) else {
        return Ok(());
    };
    let mut unmanaged = service.unmanaged_databases.0.clone();
    if !unmanaged.iter().any(|n| n == name) {
        unmanaged.push(name.to_owned());
    }
    update!(service {
        unmanaged_databases: Json(unmanaged)
    })
    .await
}

/// The address, credentials and variables a service uses, from the same machine and over
/// WireGuard. Adopted databases are reached the way their own Compose file says.
fn connections(database: &Database, server: Option<&Server>) -> serde_json::Value {
    if !database.is_managed() {
        return json!([]);
    }

    let rows = [
        ("Services on the same machine", Some(database.local_endpoint())),
        ("Over WireGuard", database.wireguard_endpoint(server)),
    ];

    rows.into_iter()
        .filter_map(|(label, endpoint)| Some((label, endpoint?)))
        .map(|(label, endpoint)| {
            let variables: Vec<_> = database
                .variables(&endpoint)
                .into_iter()
                .map(|(key, value)| json!({ "key": key, "value": value }))
                .collect();
            json!({ "label": label, "host": endpoint.host, "port": endpoint.port, "variables": variables })
        })
        .collect()
}
