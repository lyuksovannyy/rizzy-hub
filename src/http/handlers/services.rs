use hub_ops::Stack;
use laravel::config::Section;
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::json;

use crate::config::hub::Hub;
use crate::models::{
    Backup, BackupCopy, Database, Deployment, ManagedDnsRecord, Project, Proxy, S3Destination, Server, Service,
    ServiceDomain, parse_env,
};
use crate::support::deploys::{self, Action};
use crate::support::proxies;
use crate::support::{backups, databases};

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

pub async fn show(hub: Section<Hub>, mut service: Service) -> laravel::Result<Page> {
    deploys::recover().await?;
    service.refresh().await?;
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
    let timezone = hub.timezone().iana_name().unwrap_or("UTC").to_owned();
    let servers = Server::query().order_by(Server::name.asc()).get().await?;
    let env = service.env.as_deref().cloned().unwrap_or_default();
    let links = databases::links(&service).await?;
    let adopted = Database::query()
        .filter(Database::service_id.eq(service.id))
        .order_by(Database::name.asc())
        .get()
        .await?;
    let (stack, detected) = match links.stack(&service) {
        Ok(stack) => (
            json!({ "volumes": stack.volumes, "warnings": stack.warnings, "error": null }),
            detected(&stack, &adopted),
        ),
        Err(error) => (
            json!({ "volumes": [], "warnings": [], "error": error.to_string() }),
            json!([]),
        ),
    };
    let variables: Vec<&String> = links.variables.keys().collect();
    let domains = domain_rows(&service).await?;
    let proxies = proxy_choices().await?;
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
            detected,
            variables,
            deployments,
            backups,
            destinations,
            timezone,
            servers,
            domains,
            proxies,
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
            let dumps = backup.dump_names();
            json!({
                "id": backup.id,
                "trigger": backup.trigger,
                "status": backup.status,
                "size": backups::human_size(backup.size_bytes.max(0) as u64),
                "volumes": volumes,
                "dumps": dumps,
                "log": backup.log,
                "created_at": backup.created_at,
                "copies": copies,
            })
        })
        .collect())
}

/// Compose services running a database image the hub knows how to dump, offered for adoption.
fn detected(stack: &Stack, adopted: &[Database]) -> serde_json::Value {
    stack
        .services
        .iter()
        .filter_map(|service| {
            let engine = hub_ops::Engine::detect(&service.image)?;
            let container = stack.container_name(&service.name);
            let database = adopted.iter().find(|d| d.container == container);
            Some(json!({
                "service": service.name,
                "engine": engine.label(),
                "database_id": database.map(|d| d.id),
            }))
        })
        .collect()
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

    if !form.forget && deploys::busy(&service).await? {
        inertia::flash("error", "Wait for the running operation to finish.")?;
        return Ok(Redirect::back());
    }
    proxies::detach(&hub, &service).await?;

    if form.forget {
        service.delete().await?;
        return Ok(redirect!(super::projects::show, &project));
    }

    deploys::start(&service, Action::Remove { volumes: form.volumes }, Hub::clone(&hub)).await?;
    inertia::flash("toast", format!("Removing {}…", service.name))?;

    Ok(redirect!(super::projects::show, &project))
}

/// Each domain with the proxy's server name and the DNS records the hub made for it.
async fn domain_rows(service: &Service) -> laravel::Result<Vec<serde_json::Value>> {
    let domains = ServiceDomain::query()
        .filter(ServiceDomain::service_id.eq(service.id))
        .order_by(ServiceDomain::hostname.asc())
        .get()
        .await?;

    let mut rows = Vec::new();
    for domain in domains {
        let proxy = Proxy::find_or_fail(domain.proxy_id).await?;
        let server = Server::find_or_fail(proxy.server_id).await?;
        let records: Vec<String> = ManagedDnsRecord::query()
            .filter(ManagedDnsRecord::owner.eq(domain.dns_owner()))
            .get()
            .await?
            .into_iter()
            .map(|record| format!("{} {}", record.record_type, record.name))
            .collect();
        rows.push(json!({ "domain": domain, "server": server.name, "proxy_status": proxy.status, "records": records }));
    }

    Ok(rows)
}

async fn proxy_choices() -> laravel::Result<Vec<serde_json::Value>> {
    let mut choices = Vec::new();
    for proxy in Proxy::query().order_by(Proxy::id.asc()).get().await? {
        let server = Server::find_or_fail(proxy.server_id).await?;
        choices.push(json!({ "id": proxy.id, "server": server.name, "address": proxies::public_address(&server) }));
    }

    Ok(choices)
}
