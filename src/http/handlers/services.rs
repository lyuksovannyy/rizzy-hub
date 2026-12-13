use hub_ops::Stack;
use laravel::config::Section;
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::json;

use crate::config::hub::Hub;
use crate::models::{Backup, BackupCopy, Deployment, Project, S3Destination, Server, Service, parse_env};
use crate::support::backups;
use crate::support::deploys::{self, Action};

#[laravel::input]
#[validate(authenticated)]
pub struct NewService {
    #[validate(required, max_length(60))]
    pub name: String,
    /// `local`, or a server's ID.
    #[validate(required, max_length(20))]
    pub server: String,
    #[validate(required, max_length(200000))]
    pub compose: String,
    #[validate(max_length(65535))]
    pub env: Option<String>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct ServiceChanges {
    #[validate(required, max_length(200000))]
    pub compose: String,
    #[validate(max_length(65535))]
    pub env: Option<String>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct Removal {
    /// Also delete the named volumes, which is the service's data.
    #[serde(default)]
    pub volumes: bool,
    /// Drop the service from the hub without touching its machine.
    #[serde(default)]
    pub forget: bool,
}

/// Refuses a Compose file the deploy would refuse, so the mistake shows on the form.
fn check_compose(compose: &str, env: Option<&str>) -> laravel::Result<()> {
    if let Err(error) = Stack::parse("check", compose, &parse_env(env.unwrap_or_default())) {
        invalid!(compose => error.to_string());
    }
    Ok(())
}

pub async fn store(project: Project, Valid(form): Valid<NewService>) -> laravel::Result<Redirect> {
    check_compose(&form.compose, form.env.as_deref())?;

    let server_id = match form.server.as_str() {
        "local" => None,
        id => {
            let Ok(server) = id.parse::<u64>() else {
                invalid!(server => "Pick a server.");
            };
            Some(Server::find_or_fail(server).await?.id)
        }
    };

    let service = create!(Service {
        project: &project,
        server_id,
        name: &form.name,
        app_name: Service::app_name_for(&form.name),
        compose: &form.compose,
        env: form.env.as_deref().filter(|e| !e.trim().is_empty()),
    })
    .await?;

    Ok(redirect!(show, &service))
}

pub async fn show(hub: Section<Hub>, service: Service) -> laravel::Result<Page> {
    let project = Project::find_or_fail(service.project_id).await?;
    let server = match service.server_id {
        Some(id) => Some(Server::find_or_fail(id).await?),
        None => None,
    };
    let deployments = Deployment::query()
        .filter(Deployment::service_id.eq(service.id))
        .order_by(Deployment::id.desc())
        .limit(10)
        .get()
        .await?;
    let backups = backup_list(&service).await?;
    let destinations = S3Destination::by_priority().await?.len();
    let servers = Server::query().order_by(Server::name.asc()).get().await?;
    let env = service.env.as_deref().cloned().unwrap_or_default();
    let stack = match service.stack() {
        Ok(stack) => json!({ "volumes": stack.volumes, "warnings": stack.warnings, "error": null }),
        Err(error) => json!({ "volumes": [], "warnings": [], "error": error.to_string() }),
    };
    let target = service.target();
    let app_name = service.app_name.clone();
    let hub = Hub::clone(&hub);
    let lookup = service.clone();

    Ok(inertia::render(
        "Services/Show",
        props! {
            service,
            project,
            server,
            target,
            env,
            stack,
            deployments,
            backups,
            destinations,
            servers,
            containers => inertia::lazy(async move || {
                let listed = match deploys::podman(&lookup, &hub).await {
                    Ok(podman) => podman.stack_containers(&app_name).await.map_err(|e| e.to_string()),
                    Err(error) => Err(error.to_string()),
                };
                match listed {
                    Ok(containers) => json!({ "list": containers, "error": null }),
                    Err(error) => json!({ "list": [], "error": error }),
                }
            }),
        },
    ))
}

/// The newest backups, each with where its copies went.
async fn backup_list(service: &Service) -> laravel::Result<Vec<serde_json::Value>> {
    let backups = Backup::query()
        .filter(Backup::service_id.eq(service.id))
        .order_by(Backup::id.desc())
        .limit(20)
        .get()
        .await?;
    let destinations = S3Destination::by_priority().await?;
    let copies = BackupCopy::query()
        .filter(BackupCopy::backup_id.is_in(backups.iter().map(|b| b.id).collect::<Vec<_>>()))
        .get()
        .await?;

    Ok(backups
        .into_iter()
        .map(|backup| {
            let copies: Vec<_> = destinations
                .iter()
                .filter_map(|destination| {
                    let copy = copies
                        .iter()
                        .find(|c| c.backup_id == backup.id && c.s3_destination_id == destination.id)?;
                    Some(json!({
                        "destination": destination.name,
                        "status": copy.status,
                        "detail": copy.detail,
                    }))
                })
                .collect();
            let volumes = backup.volume_names();
            json!({
                "id": backup.id,
                "trigger": backup.trigger,
                "status": backup.status,
                "size": backups::human_size(backup.size_bytes.max(0) as u64),
                "volumes": volumes,
                "log": backup.log,
                "created_at": backup.created_at,
                "copies": copies,
            })
        })
        .collect())
}

pub async fn update(mut service: Service, Valid(form): Valid<ServiceChanges>) -> laravel::Result<Redirect> {
    check_compose(&form.compose, form.env.as_deref())?;

    update!(service {
        compose: &form.compose,
        env: form.env.as_deref().filter(|e| !e.trim().is_empty()),
    })
    .await?;
    inertia::flash("toast", "Saved. Deploy to apply it.")?;

    Ok(Redirect::back())
}

pub async fn destroy(hub: Section<Hub>, service: Service, Valid(form): Valid<Removal>) -> laravel::Result<Redirect> {
    let project = Project::find_or_fail(service.project_id).await?;

    if form.forget {
        service.delete().await?;
        return Ok(redirect!(super::projects::show, &project));
    }
    if deploys::busy(&service).await? {
        inertia::flash("error", "Wait for the running operation to finish.")?;
        return Ok(Redirect::back());
    }

    deploys::start(&service, Action::Remove { volumes: form.volumes }, Hub::clone(&hub)).await?;
    inertia::flash("toast", format!("Removing {}…", service.name))?;

    Ok(redirect!(super::projects::show, &project))
}
