use hub_ops::Stack;
use hub_ops::compose_ports::fill_ports;
use hub_ops::proxy::Scope;
use laravel::config::Section;
use laravel::crypt;
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::{Sometimes, invalid};
use serde_json::json;

use crate::config::hub::Hub;
use crate::http::handlers::{deployments, dump_backups, service_backups, service_compose_edits};
use crate::models::{
    Database, Deployment, GitProvider, ManagedDnsRecord, Project, Proxy, Server, Service, ServiceDomain, parse_env,
};
use crate::support::backup_plans;
use crate::support::deploys::{self, Action};
use crate::support::git;
use crate::support::lists::ListQuery;
use crate::support::live_status::{self, LiveStatuses};
use crate::support::looks::{self, AppIcons};
use crate::support::proxies;
use crate::support::{
    agents, authentik, authentik_setup, backups, container_icons, databases, env_edits, guards, machines, outposts,
    port_pairs, proxy_logs, sso_wiring,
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
}

/// Refuses a Compose file the deploy would refuse, so the mistake shows on the form.
fn check_repository_compose(compose: &str, env: Option<&str>) -> laravel::Result<()> {
    if let Err(error) = Stack::parse("check", compose, &parse_env(env.unwrap_or_default())) {
        invalid!(compose => error.to_string());
    }
    Ok(())
}

pub(super) const NOTHING_TO_BUILD_FROM: &str =
    "`build:` needs a repository to build from. Deploy from Git, or point the service at an image.";

/// A pasted file has no repository around it, so it can't build images.
fn check_compose(compose: &str, env: Option<&str>) -> laravel::Result<()> {
    match Stack::parse("check", compose, &parse_env(env.unwrap_or_default())) {
        Err(error) => invalid!(compose => error.to_string()),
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
    })
    .await?;
    databases::adopt_detected(&service).await?;

    // Where its file comes from is the next question...
    Ok(Redirect::to(format!("/services/{}?tab=compose", service.uuid)))
}

fn saved_message(adopted: &[String], kept: &[String], backed_up: bool) -> String {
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

    message + " Deploy to apply it."
}

pub async fn show(hub: Section<Hub>, mut service: Service, asked: ListQuery) -> laravel::Result<Page> {
    let activity = json!({
        "deploying": deploys::unfinished(&service).await?,
        "backing_up": backups::running(&service).await?,
        "finishing": deploys::finishing(&service).await?,
    });
    proxies::internal_host(&service).await?;
    service.refresh().await?;
    authentik::forget_first_admin(&mut service).await?;
    let project = Project::find_or_fail(service.project_id).await?;
    let server = match service.server_id {
        Some(id) => Some(Server::find_or_fail(id).await?),
        None => None,
    };
    let backup_plan = service_backups::plan(&service, &project).await?;
    let destinations = dump_backups::destination_names().await?;
    let tz = hub.timezone();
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
    let (stack, detected) = match links.stack(&service) {
        Ok(stack) => (
            json!({
                "volumes": stack.volumes,
                "warnings": service_compose_edits::warnings(&service, &stack).await?,
                "error": null,
                "apps": stack
                    .services
                    .iter()
                    .filter(|s| hub_ops::Engine::detect(&s.image).is_none())
                    .map(|s| s.name.as_str())
                    .collect::<Vec<_>>(),
            }),
            detected(&stack, &adopted),
        ),
        Err(error) => (
            json!({
                "volumes": [],
                "warnings": [],
                "error": (!blank).then(|| error.to_string()),
                "apps": [],
            }),
            json!([]),
        ),
    };
    let engines = databases::engines();
    let variables: Vec<&String> = links.variables.keys().collect();
    let git = git_props(&service).await?;
    let target = server
        .as_ref()
        .map_or_else(|| "local".to_owned(), |server| server.uuid.to_string());
    let app_name = service.app_name.clone();
    let app_icon = AppIcons::load().await?.of(service.id).map(str::to_owned);
    let hub = Hub::clone(&hub);
    let [lookup, on_domains, signing_in, deployed, backed_up] = std::array::from_fn(|_| service.clone());
    let (deployments_asked, days) = (asked.clone(), tz.clone());
    let service = live_status::row(&service, LiveStatuses::load().await?.of(&service));

    Ok(inertia::render(
        "Services/Show",
        props! {
            service,
            blank,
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
            detected,
            engines,
            variables,
            activity,
            latest_deployment => latest_deployment(deployed.id).await?,
            deployments => inertia::lazy(async move || {
                let rows = Deployment::query().filter(Deployment::service_id.eq(deployed.id));
                deployments::page(&deployments_asked, "service-deployments", rows, Some("action"), &days).await
            }),
            backup_plan,
            backups => inertia::lazy(async move || service_backups::page(&asked, &backed_up, &tz).await),
            destinations,
            timezone,
            servers,
            domains => inertia::lazy(async move || domain_rows(&on_domains).await),
            sign_in => inertia::lazy(async move || sign_in_props(&signing_in).await),
            proxies => inertia::lazy(proxy_choices),
            git,
            git_providers => inertia::lazy(async || GitProvider::query().order_by(GitProvider::name.asc()).get().await),
            containers => inertia::lazy(async move || {
                let listed = match deploys::containers(&lookup, &hub).await {
                    Ok(containers) => machines::answer(containers.stack_containers(&app_name)).await,
                    Err(error) => Err(error.to_string()),
                };
                match listed {
                    Ok(containers) => {
                        let list = containers.iter().map(|container| {
                            let mut row = json!(container);
                            // The engine calls one that fails its health check "running".
                            row["state"] = container.condition().into();
                            row
                        });
                        json!({ "list": list.collect::<Vec<_>>(), "error": null })
                    }
                    Err(error) => json!({ "list": [], "error": error }),
                }
            }),
        },
    ))
}

/// Where the Compose file comes from, and what to paste into the provider's webhook form.
async fn git_props(service: &Service) -> laravel::Result<serde_json::Value> {
    let Some(source) = service.source() else {
        return Ok(serde_json::Value::Null);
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
            let changed = file.path == source.path && file.is_outdated(original);
            json!({ "path": file.path, "changed": changed })
        })
        .collect();

    Ok(json!({
        "provider": provider.as_ref().map(|p| json!({ "uuid": p.uuid, "name": p.name, "kind": p.kind, "base_url": p.base_url })),
        "url": service.git_url,
        "repository": service.repository,
        "branch": source.branch,
        "compose_path": source.path,
        "overrides": overrides,
        "commit": service.commit,
        "webhook_url": laravel::url::to(&format!("/api/git/webhooks/{}", service.uuid)),
        "webhook_secret": service.webhook_secret.as_deref(),
    }))
}

/// The last operation with the end of its log, where a failure usually explains itself.
async fn latest_deployment(service_id: u64) -> laravel::Result<Option<serde_json::Value>> {
    const LINES: usize = 20;
    let latest = Deployment::query()
        .filter(Deployment::service_id.eq(service_id))
        .order_by(Deployment::id.desc())
        .first()
        .await?;

    Ok(latest.map(|deployment| {
        let log = deployment.log.as_deref().unwrap_or_default().trim_end();
        let lines: Vec<&str> = log.lines().collect();
        json!({
            "uuid": deployment.uuid,
            "action": deployment.action,
            "status": deployment.status,
            "trigger": deployment.trigger,
            "created_at": deployment.created_at,
            "finished_at": deployment.finished_at,
            "log": lines[lines.len().saturating_sub(LINES)..].join("\n"),
        })
    }))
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
                "image": service.image,
                "container": container,
                "dump": engine.dump_extension().is_some(),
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
    let from_git = service.source().is_some();
    let compose = match (from_git, form.compose) {
        (true, Some(compose)) => compose,
        (false, Some(compose)) => fill_ports(&compose),
        (true, None) => service.compose.clone(),
        (false, None) => invalid!(compose => "The Compose file can't be empty."),
    };
    match from_git {
        true => check_repository_compose(&compose, Some(&env))?,
        false => check_compose(&compose, Some(&env))?,
    }

    let before = service.compose.clone();
    let compose = match from_git && differs {
        true => {
            git::save_compose(&mut service, &compose).await?;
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
    container_icons::refresh_changed(&hub, &before, &service)?;
    let adopted = databases::adopt_detected(&service).await?;
    inertia::flash(
        "toast",
        saved_message(&adopted, &kept, backup_plans::load(&service).await?.enabled),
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

    if form.forget {
        proxies::detach(&hub, &service).await?;
        let removed = service.clone();
        sso_wiring::removing(&removed).await?;
        outposts::delete_service(&hub, service).await?;
        // Another T3 Code takes over when that was the main one...
        agents::main_or_oldest().await?;
        authentik::forget_removed_later(&hub, &removed)?;
        proxy_logs::grafana_changed(&hub, &removed).await?;
        return Ok(redirect!(super::projects::show, &project));
    }

    let removal = Action::Remove { volumes: form.volumes };
    if deploys::start_if_free(&service, removal, Hub::clone(&hub))
        .await?
        .is_none()
    {
        inertia::flash("error", deploys::busy_message(&service).await?)?;
        return Ok(Redirect::back());
    }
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

    let published = port_pairs::published_by(service).await?.unwrap_or_default();
    let mut rows = Vec::new();
    for mut domain in domains {
        domain.fill_container_port(&published);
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
        rows.push(json!({
            "domain": domain,
            "on_lan": on_lan,
            "guard": guards::standing(&domain, &proxy).await?,
            "server": server.name,
            "proxy": proxy.uuid,
            "proxy_status": proxy.status,
            "records": records,
            "authentik": authentik,
        }));
    }

    Ok(rows)
}

/// What the page needs to put Authentik's sign-in in front of a domain, and how the app's own
/// sign-in stands: the Single sign-on page connects that.
async fn sign_in_props(service: &Service) -> laravel::Result<serde_json::Value> {
    let mut installs = Vec::new();
    for install in authentik::installs().await? {
        let project = Project::find_or_fail(install.project_id).await?;
        installs.push(json!({
            "uuid": install.uuid,
            "name": install.name,
            "project": project.name,
            // Why nothing new can be connected to it...
            "blocked": authentik_setup::ready(&install).await?.err(),
        }));
    }

    Ok(json!({
        "connection": sso_wiring::connection_of(service).await?,
        "installs": installs,
    }))
}

async fn proxy_choices() -> laravel::Result<Vec<serde_json::Value>> {
    let mut choices = Vec::new();
    for proxy in Proxy::query().order_by(Proxy::id.asc()).get().await? {
        let server = Server::find_or_fail(proxy.server_id).await?;
        choices.push(json!({
            "uuid": proxy.uuid,
            "server": server.name,
            "address": proxies::public_address(&server),
            "lan_address": proxy.lan_address,
        }));
    }

    Ok(choices)
}
