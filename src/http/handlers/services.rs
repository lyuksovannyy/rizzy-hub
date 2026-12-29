use std::collections::BTreeMap;

use hub_ops::compose_errors::explain;
use hub_ops::compose_ports::fill_ports;
use hub_ops::inventory::is_anonymous;
use hub_ops::labels::SERVICE_LABEL;
use hub_ops::proxy::Scope;
use hub_ops::rollout::{NEXT, is_on_trial};
use hub_ops::{ContainerDetails, Stack, VolumeKind};
use laravel::config::Section;
use laravel::crypt;
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::{Sometimes, invalid};
use serde_json::{Value, json};

use crate::config::hub::Hub;
use crate::http::handlers::operation_logs::reason;
use crate::http::handlers::{deployments, dump_backups, service_backups, service_compose_edits};
use crate::models::{
    Database, Deployment, GitProvider, ManagedDnsRecord, Project, Proxy, Server, Service, ServiceDomain, parse_env,
};
use crate::support::backup_plans;
use crate::support::backup_removals::{self, Stored};
use crate::support::deploys::{self, Action};
use crate::support::displays::Displays;
use crate::support::git::{self, Opened};
use crate::support::lists::ListQuery;
use crate::support::live_status::{self, LiveStatuses};
use crate::support::looks::{self, AppIcons};
use crate::support::proxies;
use crate::support::{
    agents, authentik, backups, container_icons, databases, env_edits, guards, image_updates, machines, middlewares,
    outcomes, outposts, port_pairs, proxy_logs, proxy_ports, rollbacks, rollout_recovery, sso_wiring,
};

#[laravel::input]
#[validate(authenticated)]
pub struct NewService {
    #[validate(required, max_length(60))]
    pub name: String,
    /// `local`, or a server's UUID.
    #[validate(required, max_length(36))]
    pub server: String,
    #[validate(max_length(200))]
    pub summary: Option<String>,
    /// Left out, the service starts blank and gets its file, or a repository, on its own page.
    #[validate(max_length(200000))]
    pub compose: Option<String>,
    #[validate(max_length(65535))]
    pub env: Option<String>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct ServiceChanges {
    /// Overrides the repository's file while the service deploys from one.
    #[validate(max_length(200000))]
    pub compose: Option<String>,
    /// `Service::compose_version` of the file `compose` was edited from. Left out, nothing is compared.
    #[validate(max_length(64))]
    pub compose_opened: Option<String>,
    /// Left out means unchanged: the page may hide its editor. Sent empty clears it.
    #[validate(max_length(65535))]
    pub env: Sometimes<Option<String>>,
    /// The page's `env_opened`: the environment as it was when the editor was opened.
    #[validate(max_length(500000))]
    pub env_opened: Option<String>,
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
    /// Also delete its backups from every S3 destination.
    #[serde(default)]
    pub backups: bool,
}

/// Refuses a Compose file the deploy would refuse, so the mistake shows on the form.
fn check_repository_compose(compose: &str, env: Option<&str>) -> laravel::Result<()> {
    if let Err(error) = Stack::parse("check", compose, &parse_env(env.unwrap_or_default())) {
        invalid!(compose => explain(&error, compose));
    }
    Ok(())
}

pub(super) const NOTHING_TO_BUILD_FROM: &str =
    "`build:` needs a repository to build from. Deploy from Git, or point the service at an image.";

/// A pasted file has no repository around it, so it can't build images.
fn check_compose(compose: &str, env: Option<&str>) -> laravel::Result<()> {
    match Stack::parse("check", compose, &parse_env(env.unwrap_or_default())) {
        Err(error) => invalid!(compose => explain(&error, compose)),
        Ok(stack) if stack.builds() => invalid!(compose => NOTHING_TO_BUILD_FROM),
        Ok(_) => Ok(()),
    }
}

pub async fn store(project: Project, Valid(form): Valid<NewService>) -> laravel::Result<Redirect> {
    let compose = form.compose.as_deref().filter(|text| !text.trim().is_empty());
    if let Some(compose) = compose {
        check_compose(compose, form.env.as_deref())?;
    }

    let server_id = match form.server.as_str() {
        "local" => None,
        value => {
            let Some(server) = Server::by_uuid(value).await? else {
                invalid!(server => "Pick a server.");
            };
            server.placement()
        }
    };

    let backups = Service::backups_for(&project);
    let service = create!(Service {
        project: &project,
        server_id,
        name: &form.name,
        app_name: Service::app_name_for(&form.name),
        summary: form.summary,
        compose: compose.unwrap_or_default(),
        env: form.env.as_deref().filter(|e| !e.trim().is_empty()),
        backup_enabled: backups.backup_enabled,
        backup_enabled_at: backups.backup_enabled_at,
        backup_schedule: backups.backup_schedule,
        backup_hour: backups.backup_hour,
        backup_keep: backups.backup_keep,
    })
    .await?;
    databases::adopt_detected(&service).await?;

    // Where its file comes from is the next question...
    Ok(Redirect::to(format!("/services/{}?tab=compose", service.uuid)))
}

fn saved_message(adopted: &[String], kept: &[String], backed_up: bool, blank: bool) -> String {
    let mut message = "Saved.".to_owned();
    if !kept.is_empty() {
        message.push_str(&format!(
            " Changed since you opened this page, and kept that way: {}.",
            kept.join(", ")
        ));
    }
    if !adopted.is_empty() {
        message.push_str(&format!(
            " {} now managed as a database{}",
            adopted.join(", "),
            if backed_up {
                ", so backups dump it."
            } else {
                ". Backups of this service are off."
            }
        ));
    }

    message
        + match blank {
            true => " Add a Compose file or a repository to deploy it.",
            false => " Deploy to apply it.",
        }
}

pub async fn show(hub: Section<Hub>, mut service: Service, asked: ListQuery) -> laravel::Result<Page> {
    let activity = json!({
        "deploying": deploys::unfinished(&service).await?,
        "backing_up": backups::running(&service).await?,
        "storing_upload": backups::is_storing_upload(&service).await?,
        "finishing": deploys::finishing(&service).await?,
        "waits_for": rollout_recovery::waits_for(&service).await?,
    });
    proxies::internal_host(&service).await?;
    service.refresh().await?;
    authentik::forget_first_admin(&mut service).await?;
    let project = Project::find_or_fail(service.project_id).await?;
    let server = match service.server_id {
        Some(id) => Some(Server::find_or_fail(id).await?),
        None => None,
    };
    let backup_plan = service_backups::plan(&service, &project, &hub.timezone()).await?;
    let destinations = dump_backups::destination_names().await?;
    let (tz, kept_on) = (hub.timezone(), Hub::clone(&hub));
    let timezone = tz.iana_name().unwrap_or("UTC").to_owned();
    let servers = Server::placeable().await?;
    let env = authentik::hide_secrets(service.env.as_deref().map(String::as_str).unwrap_or_default());
    // Sealed, as it goes back in a form and could end up in the session with what was typed...
    let env_opened = crypt::encrypt_string(&env)?;
    let blank = service.is_blank();
    let links = databases::links(&service).await?;
    let adopted = Database::query()
        .filter(Database::service_id.eq(service.id))
        .order_by(Database::name.asc())
        .get()
        .await?;
    let compose_services = service_compose_edits::cards(&service, &links).await;
    let compose_version = service.compose_version();
    let displays = Displays::load().await?;
    let (stack, detected) = match links.stack(&service) {
        Ok(stack) => (
            json!({
                "volumes": stack.volumes,
                "warnings": service_compose_edits::warnings(&service, &stack).await?,
                "ports": proxy_ports::findings(&service, &stack, &service.compose).await?,
                "error": null,
                "apps": stack
                    .services
                    .iter()
                    .filter(|s| hub_ops::Engine::detect(&s.image).is_none())
                    .map(|s| s.name.as_str())
                    .collect::<Vec<_>>(),
                "displays": stack
                    .services
                    .iter()
                    .map(|s| (s.name.as_str(), displays.in_service(&stack.name, &s.name).unwrap_or_default()))
                    .collect::<BTreeMap<_, _>>(),
            }),
            detected(&stack, &adopted, &displays),
        ),
        Err(error) => (
            json!({
                "volumes": [],
                "warnings": [],
                "ports": [],
                "error": (!blank).then(|| explain(&error, &service.compose)),
                "apps": [],
                "displays": {},
            }),
            json!([]),
        ),
    };
    let engines = databases::engines();
    let variables: Vec<&String> = links.variables.keys().collect();
    let builds = links.stack(&service).is_ok_and(|stack| stack.builds());
    let git = git_props(&service, builds).await?;
    let target = server
        .as_ref()
        .map_or_else(|| "local".to_owned(), |server| server.uuid.to_string());
    let app_icon = AppIcons::load().await?.of(service.id).map(str::to_owned);
    let hub = Hub::clone(&hub);
    let [
        lookup,
        on_domains,
        signing_in,
        deployed,
        backed_up,
        service_updates,
        saved,
    ] = std::array::from_fn(|_| service.clone());
    let (deployments_asked, days) = (asked.clone(), tz.clone());
    let is_busy = activity["deploying"] == true || activity["backing_up"] == true;
    let outcome = match is_busy {
        true => None,
        false => outcomes::last(&service).await?,
    };
    let service = live_status::row(&service, LiveStatuses::load().await?.of(&service));

    Ok(inertia::render(
        "Services/Show",
        props! {
            service,
            blank,
            outcome,
            app_icon,
            project,
            server,
            this_machine => looks::this_machine().await?,
            target,
            env,
            env_opened,
            stack,
            compose_services,
            compose_version,
            updates => image_updates::standings(&service_updates).await?,
            detected,
            engines,
            variables,
            activity,
            latest_deployment => latest_deployment(deployed.id).await?,
            undeployed => rollbacks::undeployed(&saved).await?,
            deployments => inertia::lazy(async move || {
                let rows = Deployment::query().filter(Deployment::service_id.eq(deployed.id));
                deployments::page(&deployments_asked, "service-deployments", rows, Some("action"), &days).await
            }),
            backup_plan,
            backups => inertia::lazy(async move || service_backups::page(&asked, &backed_up, &kept_on).await),
            destinations,
            timezone,
            servers,
            domains => inertia::lazy(async move || domain_rows(&on_domains).await),
            sign_in => inertia::lazy(async move || sign_in_props(&signing_in).await),
            git,
            git_providers => inertia::lazy(async || GitProvider::query().order_by(GitProvider::name.asc()).get().await),
            // Asked for after the page is there, so a machine that doesn't answer holds nothing up.
            containers => inertia::defer(async move || container_rows(&lookup, &hub).await),
        },
    ))
}

/// Where the Compose file comes from, and what to paste into the provider's webhook form.
async fn git_props(service: &Service, builds: bool) -> laravel::Result<Value> {
    let Some(source) = service.source() else {
        return Ok(Value::Null);
    };
    let provider = match service.git_provider_id {
        Some(id) => GitProvider::find(id).await?,
        None => None,
    };

    let original = service.repository_compose.as_deref().map(str::as_bytes);
    let overrides: Vec<_> = git::overrides(service)
        .await?
        .iter()
        .map(|file| {
            let (changed, there) = match file.path == source.path {
                true => (file.is_outdated(original), original.is_some()),
                false => (file.was_outdated(), file.repository_hash.is_some()),
            };
            json!({ "path": file.path, "changed": changed, "gone": changed && !there })
        })
        .collect();

    Ok(json!({
        "provider": provider.as_ref().map(|p| json!({ "uuid": p.uuid, "name": p.name, "kind": p.kind, "base_url": p.base_url })),
        "url": service.git_url,
        "repository": service.repository,
        "branch": source.branch,
        "compose_path": source.path,
        "builds": builds,
        "overrides": overrides,
        "commit": service.commit,
        "webhook_url": laravel::url::to(&format!("/api/git/webhooks/{}", service.uuid)),
        "webhook_secret": service.webhook_secret.as_deref(),
    }))
}

/// What of the service is on its machine. A container a deploy is still trying out is left out: it
/// goes or takes the place of the one beside it. Only when that one doesn't run is it shown, because
/// then it is all that serves.
async fn container_rows(service: &Service, hub: &Hub) -> laravel::Result<Value> {
    let listed = match deploys::containers(service, hub).await {
        Ok(containers) => machines::answer(containers.stack_details(&service.app_name)).await,
        Err(error) => Err(error.to_string()),
    };
    let containers = match listed {
        Ok(containers) => containers,
        Err(error) => return Ok(json!({ "list": [], "error": error })),
    };
    let displays = Displays::load().await?;
    let list: Vec<Value> = containers
        .iter()
        .filter(|container| !is_on_trial(&container.name) || serves_alone(container, &containers))
        .map(|container| container_row(container, &displays))
        .collect();

    Ok(json!({ "list": list, "error": null }))
}

/// Whether a deploy's new container runs while the one it replaces is gone or stopped.
fn serves_alone(container: &ContainerDetails, all: &[ContainerDetails]) -> bool {
    let is_running = |container: &ContainerDetails| container.state == "running";

    container.name.strip_prefix(NEXT).is_some_and(|replaced| {
        is_running(container) && !all.iter().any(|other| other.name == replaced && is_running(other))
    })
}

fn container_row(container: &ContainerDetails, displays: &Displays) -> Value {
    let (status, status_detail) = container.condition();
    let reason = match status {
        "unhealthy" => container.health_output.as_deref(),
        "failed" => Some(container.error.as_str()).filter(|error| !error.is_empty()),
        _ => None,
    };
    let volumes: Vec<Value> = container
        .mounts
        .iter()
        .filter(|mount| mount.kind == "volume")
        .map(|mount| json!({ "name": mount.source, "target": mount.target, "unnamed": is_anonymous(&mount.source) }))
        .collect();

    json!({
        "name": container.name,
        "service": container.labels.get(SERVICE_LABEL),
        "display": displays.of(&container.name, &container.image, &container.labels),
        "image": container.image,
        "status": status,
        "status_detail": status_detail,
        "reason": reason,
        "has_check": container.health.is_some(),
        "started": container.started,
        "ports": container.ports,
        "volumes": volumes,
    })
}

/// The last operation, without its log: only the reason, when it failed.
async fn latest_deployment(service_id: u64) -> laravel::Result<Option<Value>> {
    let latest = Deployment::query()
        .filter(Deployment::service_id.eq(service_id))
        .order_by(Deployment::id.desc())
        .first()
        .await?;

    Ok(latest.map(|deployment| {
        let ended_badly = ["failed", "cancelled"].contains(&deployment.status.as_str());
        json!({
            "uuid": deployment.uuid,
            "action": deployment.action,
            "status": deployment.status,
            "trigger": deployment.trigger,
            "reason": reason(deployment.log.as_deref().filter(|_| ended_badly)),
            "commit": deployment.commit,
            "images": deployments::image_tags(deployment.commit.as_deref(), deployment.compose.as_deref()),
            "cancelling": deployment.cancel_requested_at.is_some(),
            "created_at": deployment.created_at,
            "finished_at": deployment.finished_at,
        })
    }))
}

/// Compose services running a database image the hub knows how to dump, offered for adoption.
fn detected(stack: &Stack, adopted: &[Database], displays: &Displays) -> Value {
    let has_backups = !stack.backed_up_volumes().is_empty();

    stack
        .services
        .iter()
        .filter_map(|service| {
            let engine = hub_ops::Engine::detect(&service.image)?;
            let container = stack.container_name(&service.name);
            let database = adopted.iter().find(|d| d.container == container);
            let dump = engine.dump_extension().is_some();
            let keeps_data = stack
                .volumes
                .iter()
                .any(|volume| volume.service == service.name && volume.kind == VolumeKind::Named);
            // A service without a volume of its own is never backed up, so nothing is dumped either.
            let backup = match (dump && database.is_some(), keeps_data) {
                (true, _) if has_backups => "dumped",
                (false, true) if dump => "raw",
                (false, true) => "volume",
                _ => "none",
            };
            Some(json!({
                "service": service.name,
                "engine": engine.label(),
                "brand": engine.brand(),
                "display": displays.in_service(&stack.name, &service.name).unwrap_or_default(),
                "image": service.image,
                "container": container,
                "dump": dump,
                "backup": backup,
                "database": database.map(|d| d.uuid),
            }))
        })
        .collect()
}

pub async fn update(
    hub: Section<Hub>,
    mut service: Service,
    Valid(form): Valid<ServiceChanges>,
) -> laravel::Result<Redirect> {
    let differs = form.compose.as_deref().is_some_and(|text| text != service.compose);
    let stale = form
        .compose_opened
        .as_deref()
        .is_some_and(|opened| opened != service.compose_version());
    if differs && stale {
        invalid!(compose => "The Compose file changed since you opened it. Look at the saved one, then save yours over it or discard your draft.");
    }

    let saved = service.env.as_deref().map(String::as_str).unwrap_or_default();
    let (env, kept) = match form.env {
        Sometimes::Missing => (saved.to_owned(), Vec::new()),
        Sometimes::Present(edited) => {
            let edited = edited.unwrap_or_default();
            let opened = form
                .env_opened
                .as_deref()
                .and_then(|sealed| crypt::decrypt_string(sealed).ok());
            let (edited, kept) = match opened {
                Some(opened) => env_edits::keep_changes(&edited, &opened, &authentik::hide_secrets(saved)),
                None => (edited, Vec::new()),
            };
            (authentik::restore_secrets(&edited, saved), kept)
        }
    };
    // A repository may need variables its file can't be read without, so they come first...
    let still_blank = service.is_blank() && form.compose.as_deref().is_none_or(|text| text.trim().is_empty());
    if still_blank {
        update!(service {
            env: Some(env).filter(|e| !e.trim().is_empty())
        })
        .await?;
        inertia::flash("toast", saved_message(&[], &kept, false, true))?;
        return Ok(Redirect::back());
    }

    let from_git = service.source().is_some();
    let compose = match (from_git, form.compose) {
        (true, Some(compose)) => compose,
        (false, Some(compose)) => fill_ports(&compose),
        (true, None) => service.compose.clone(),
        (false, None) => invalid!(compose => "The Compose file can't be empty."),
    };
    match from_git {
        // The repository's own file may be one the hub can't deploy, and no reason to lose what was
        // typed beside it.
        true if !differs => {}
        true => check_repository_compose(&compose, Some(&env))?,
        false => check_compose(&compose, Some(&env))?,
    }

    let before = container_icons::wanted(&service).await?;
    let compose = match from_git && differs {
        true => {
            git::save_compose(&mut service, &compose, Opened::Nothing).await?;
            service.compose.clone()
        }
        // Unedited, it is no override: after a rollback it differs from the repository's.
        false => compose,
    };
    update!(service {
        compose: compose,
        env: Some(env).filter(|e| !e.trim().is_empty()),
    })
    .await?;
    container_icons::refresh_changed(&hub, &before, &service).await?;
    let adopted = databases::adopt_detected(&service).await?;
    inertia::flash(
        "toast",
        saved_message(&adopted, &kept, backup_plans::load(&service).await?.enabled, false),
    )?;

    Ok(Redirect::back())
}

pub async fn destroy(hub: Section<Hub>, service: Service, Valid(form): Valid<Removal>) -> laravel::Result<Redirect> {
    let project = Project::find_or_fail(service.project_id).await?;

    let dependents = authentik::dependents(&service).await?;
    if !dependents.is_empty() {
        inertia::flash(
            "error",
            format!(
                "{} is still the sign-in for {}. Disconnect them first: without it their sign-in stops working.",
                service.name,
                dependents.join(", ")
            ),
        )?;
        return Ok(Redirect::back());
    }

    // Read now, because their rows go with the service.
    let stored = match form.backups {
        true => Some(Stored::of(&service).await?),
        false => None,
    };
    if form.forget {
        proxies::detach(&hub, &service).await?;
        rollout_recovery::abandon(
            &service,
            "Given up: the service was removed from the hub without asking its machine.",
        )
        .await?;
        let removed = service.clone();
        sso_wiring::removing(&removed).await?;
        outposts::delete_service(&hub, service).await?;
        backup_removals::follow(&removed, None, stored).await?;
        // Another T3 Code takes over when that was the main one...
        agents::main_or_oldest().await?;
        authentik::forget_removed_later(&hub, &removed)?;
        proxy_logs::grafana_changed(&hub, &removed).await?;
        return Ok(redirect!(super::projects::show, &project));
    }

    let removal = Action::Remove { volumes: form.volumes };
    let Some(removing) = deploys::start_if_free(&service, removal, Hub::clone(&hub)).await? else {
        inertia::flash("error", deploys::busy_message(&service).await?)?;
        return Ok(Redirect::back());
    };
    backup_removals::follow(&service, Some(&removing), stored).await?;
    inertia::flash("toast", format!("Removing {}…", service.name))?;

    Ok(redirect!(super::projects::show, &project))
}

/// Each domain with the proxy's server name and the DNS records the hub made for it.
async fn domain_rows(service: &Service) -> laravel::Result<Vec<Value>> {
    let domains = ServiceDomain::query()
        .filter(ServiceDomain::service_id.eq(service.id))
        .order_by(ServiceDomain::hostname.asc())
        .get()
        .await?;

    let published = port_pairs::published_by(service).await?.unwrap_or_default();
    let mut rows = Vec::new();
    for mut domain in domains {
        domain.follow_compose(&published);
        let proxy = Proxy::find_or_fail(domain.proxy_id).await?;
        let on_lan = match domain.scope_kind() {
            Scope::Lan => Some(proxies::is_on_lan(&proxy).await?),
            _ => None,
        };
        let server = Server::find_or_fail(proxy.server_id).await?;
        let records: Vec<String> = ManagedDnsRecord::query()
            .filter(ManagedDnsRecord::owner.eq(domain.dns_owner()))
            .get()
            .await?
            .into_iter()
            .map(|record| format!("{} {}", record.record_type, record.name))
            .collect();
        let authentik = match domain.authentik_id {
            Some(id) => Service::find(id).await?.map(|s| s.uuid),
            None => None,
        };
        let picks = middlewares::of(domain.id).await?;
        rows.push(json!({
            "domain": domain,
            "on_lan": on_lan,
            "middlewares": middlewares::rows(&picks),
            "middlewares_pending": !middlewares::are_taken(&proxy, &domain, &picks),
            "guard": guards::standing(&domain, &proxy).await?,
            "server": looks::machine(&server),
            "proxy": proxy.uuid,
            "proxy_status": proxy.status,
            "proxy_reason": (proxy.status == "failed").then(|| reason(proxy.status_detail.as_deref())).flatten(),
            "records": records,
            "authentik": authentik,
        }));
    }

    Ok(rows)
}

/// How the app's own sign-in stands: the Single sign-on page connects it.
async fn sign_in_props(service: &Service) -> laravel::Result<Value> {
    Ok(json!({ "connection": sso_wiring::connection_of(service).await? }))
}
