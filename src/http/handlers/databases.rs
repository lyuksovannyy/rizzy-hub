use hub_ops::Engine;
use hub_ops::database::{generate_secret, is_valid_version};
use laravel::config::Section;
use laravel::inertia::{self, Page, props};
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::json;

use crate::config::hub::Hub;
use crate::models::{Database, DatabaseBackup, Project, S3Destination, Server, Service};
use crate::support::databases::{self, Action};

#[laravel::input]
#[validate(authenticated)]
pub struct NewDatabase {
    #[validate(required, max_length(30))]
    pub name: String,
    #[validate(required, max_length(20))]
    pub engine: String,
    #[validate(max_length(64))]
    pub version: Option<String>,
    /// `local`, or a server's ID.
    #[validate(required, max_length(20))]
    pub server: String,
}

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

pub async fn store(hub: Section<Hub>, project: Project, Valid(form): Valid<NewDatabase>) -> laravel::Result<Redirect> {
    let name = form.name.trim().to_ascii_lowercase();
    if !is_valid_name(&name) {
        invalid!(name => "Use lowercase letters, digits and dashes, starting with a letter.");
    }
    let taken = Database::query()
        .filter(Database::project_id.eq(project.id))
        .filter(Database::name.eq(name.as_str()))
        .exists()
        .await?;
    if taken {
        invalid!(name => "The project already has a database with this name.");
    }
    let Some(engine) = Engine::from_key(&form.engine) else {
        invalid!(engine => "Pick an engine.");
    };
    let version = form
        .version
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or(engine.default_version())
        .to_owned();
    if !is_valid_version(&version) {
        invalid!(version => "Use an image tag such as 11.8 or 16-alpine.");
    }
    let server_id = match form.server.as_str() {
        "local" => None,
        id => {
            let Ok(server) = id.parse::<u64>() else {
                invalid!(server => "Pick a server.");
            };
            Some(Server::find_or_fail(server).await?.id)
        }
    };

    let identifier = name.replace('-', "_");
    let mut database = create!(Database {
        project: &project,
        server_id,
        service_id: None,
        name: &name,
        engine: engine.key(),
        version: Some(version),
        container: Database::container_for(&name),
        port: databases::free_port(engine, server_id).await?,
        database_name: Some(identifier.clone()),
        username: Some(identifier),
        password: Some(generate_secret()),
        root_password: Some(generate_secret()),
        log: None,
        runner: None,
    })
    .await?;
    databases::start(&mut database, Action::Deploy, Hub::clone(&hub)).await?;

    Ok(redirect!(show, &database))
}

pub async fn show(hub: Section<Hub>, mut database: Database) -> laravel::Result<Page> {
    databases::recover(&mut database).await?;
    let project = Project::find_or_fail(database.project_id).await?;
    let server = match database.server_id {
        Some(id) => Some(Server::find_or_fail(id).await?),
        None => None,
    };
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
    let backups = DatabaseBackup::query()
        .filter(DatabaseBackup::database_id.eq(database.id))
        .order_by(DatabaseBackup::id.desc())
        .limit(30)
        .get()
        .await?;
    let destinations = S3Destination::query().count().await?;
    let timezone = hub.timezone().iana_name().unwrap_or("UTC").to_owned();

    Ok(inertia::render(
        "Databases/Show",
        props! { database, project, server, service, engine, connections, backups, destinations, timezone },
    ))
}

pub async fn destroy(
    hub: Section<Hub>,
    mut database: Database,
    Valid(form): Valid<Removal>,
) -> laravel::Result<Redirect> {
    let project = Project::find_or_fail(database.project_id).await?;

    if form.forget || !database.is_managed() {
        database.delete().await?;
        return Ok(redirect!(super::projects::show, &project));
    }
    if databases::is_busy(&database) {
        inertia::flash("error", "Wait for the running operation to finish.")?;
        return Ok(Redirect::back());
    }

    databases::start(&mut database, Action::Remove { volume: form.volume }, Hub::clone(&hub)).await?;
    inertia::flash("toast", format!("Removing {}…", database.name))?;

    Ok(redirect!(super::projects::show, &project))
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

fn is_valid_name(name: &str) -> bool {
    name.len() <= 30
        && name.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !name.ends_with('-')
}
