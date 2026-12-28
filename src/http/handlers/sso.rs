use std::collections::BTreeMap;

use laravel::config::Section;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::task;
use laravel::validation::invalid;
use serde::Serialize;
use serde_json::{Value, json};

use crate::config::hub::Hub;
use crate::http::handlers::app_installs::{self, NewInstall};
use crate::http::handlers::{apps, outposts};
use crate::models::{PendingAdmin, Project, Proxy, Server, Service, ServiceDomain, SetupState, SsoProvider, User};
use crate::support::{authentik, authentik_setup, catalog, deploys, looks, sso_wiring};

#[laravel::input]
#[validate(authenticated)]
pub struct NewSignOn {
    /// `local`, or a server's UUID.
    #[validate(required, max_length(36))]
    pub server: String,
    #[validate(max_length(253))]
    pub hostname: Option<String>,
    #[validate(required, max_length(150))]
    pub name: String,
    #[validate(required, max_length(150))]
    pub username: String,
    #[transform(lowercase)]
    #[validate(required, email)]
    pub email: String,
    #[validate(required, min_length(8), max_length(200), confirmed)]
    pub password: String,
}

/// The admin for an Authentik whose setup never ended.
#[laravel::input]
#[validate(authenticated)]
pub struct AdminAccount {
    #[validate(required, max_length(150))]
    pub name: String,
    #[validate(required, max_length(150))]
    pub username: String,
    #[transform(lowercase)]
    #[validate(required, email)]
    pub email: String,
    #[validate(required, min_length(8), max_length(200), confirmed)]
    pub password: String,
}

/// A machine Authentik could go on.
#[derive(Serialize)]
struct Place {
    #[serde(flatten)]
    machine: apps::Machine,
    /// Why it can't, in words that fit every machine with the same problem.
    problem: Option<String>,
    /// What to know before it goes there.
    note: Option<String>,
}

/// Single sign-on: the Authentik everything signs in through, and how each connection to it stands.
pub async fn show(hub: Section<Hub>, Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    let mut providers = Vec::new();
    let mut unfinished = Vec::new();
    for install in authentik::installs().await? {
        let setup = authentik_setup::settle(&install).await?;
        let mut row = service_row(&install).await?;
        row["dependents"] = json!(authentik::dependents(&install).await?);
        if setup.state == SetupState::Incomplete {
            unfinished.push(install);
        }
        row["setup"] = json!(setup);
        providers.push(row);
    }
    let hub = Hub::clone(&hub);

    if sso_wiring::has_leftovers().await? {
        let hub = hub.clone();
        task::background(async move { sso_wiring::resume(&hub).await })?;
    }

    let app = catalog::find("authentik").expect("Authentik is in the catalog");
    let mut servers = vec![Server::this_machine().await?];
    servers.extend(Server::placeable().await?.into_iter().map(Some));
    let hosts: Vec<Place> = servers
        .iter()
        .map(Option::as_ref)
        .map(|server| Place {
            machine: apps::machine(server),
            problem: catalog::unfit_there(app, server),
            note: catalog::advice(app, server),
        })
        .collect();
    let mut proxies = Vec::new();
    for proxy in Proxy::query().order_by(Proxy::id.asc()).get().await? {
        let server = Server::find_or_fail(proxy.server_id).await?;
        proxies.push(json!({ "uuid": proxy.uuid, "server": server.name }));
    }
    let wiring = sso_wiring::connections().await?;
    let admin = json!({
        "name": user.name,
        "username": username_for(&user.email),
        "email": user.email,
    });

    Ok(inertia::render(
        "Sso/Show",
        props! {
            providers,
            // Both are asked for again and again while something is being wired.
            connections => wiring.clone(),
            wiring_runs => sso_wiring::is_running(&wiring).await?,
            passwords_off => SsoProvider::is_required().await?,
            hosts,
            proxies,
            admin,
            this_machine => looks::this_machine().await?,
            outposts => outposts::overview().await?,
            // Asks each unfinished Authentik who is in it, which takes a command on its machine.
            next_steps => inertia::defer(async move || {
                let mut steps = BTreeMap::new();
                for install in unfinished {
                    steps.insert(install.uuid.to_string(), authentik_setup::next_step(&hub, &install).await?);
                }
                Ok::<_, laravel::Error>(steps)
            }),
        },
    ))
}

/// Installs Authentik with the admin typed on the page: the setup creates it once Authentik
/// answers, and proves it before anything may be connected.
pub async fn store(
    hub: Section<Hub>,
    Authenticated(user): Authenticated<User>,
    Valid(form): Valid<NewSignOn>,
) -> laravel::Result<Redirect> {
    let app = catalog::find("authentik").expect("Authentik is in the catalog");
    let install = NewInstall {
        server: form.server.clone(),
        hostname: form.hostname.clone(),
    };
    let admin = checked_admin(&user, &form.username, &form.name, &form.email, &form.password)?;
    let created = app_installs::create_service(&hub, app, &install, &[], Some(admin)).await?;
    created.deploy(&hub).await?;

    Ok(redirect!(show))
}

/// Finishes a setup that never ended, with a newly typed admin. Only possible while nobody uses
/// that Authentik; afterwards the hub has no way to add or reset an admin.
pub async fn update(
    hub: Section<Hub>,
    Authenticated(user): Authenticated<User>,
    service: Service,
    Valid(form): Valid<AdminAccount>,
) -> laravel::Result<Redirect> {
    if !authentik::is_authentik(&service) {
        laravel::abort!(404);
    }
    let admin = checked_admin(&user, &form.username, &form.name, &form.email, &form.password)?;
    if deploys::busy(&service).await? {
        inertia::flash("error", deploys::busy_message(&service).await?)?;
        return Ok(redirect!(show));
    }
    if let Err(reason) = authentik_setup::finish(&hub, &service, admin).await? {
        inertia::flash("error", reason)?;
    }

    Ok(redirect!(show))
}

/// The typed admin, once the username is one Authentik takes and nobody else's.
fn checked_admin(
    user: &User,
    username: &str,
    name: &str,
    email: &str,
    password: &str,
) -> laravel::Result<PendingAdmin> {
    let username = username.trim();
    if !username
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '@'))
    {
        invalid!(username => "Use letters, digits, dots, dashes, underscores or @.");
    }
    if username.eq_ignore_ascii_case("akadmin") {
        invalid!(username => "akadmin is Authentik's own recovery account. Pick another name.");
    }

    Ok(PendingAdmin {
        username: username.to_owned(),
        name: name.trim().to_owned(),
        email: email.to_owned(),
        password: password.to_owned(),
        user_id: Some(user.id),
    })
}

/// A username suggestion from an email address: its part before the @.
fn username_for(email: &str) -> String {
    email.split('@').next().unwrap_or_default().to_owned()
}

async fn service_row(service: &Service) -> laravel::Result<Value> {
    let project = Project::find_or_fail(service.project_id).await?;
    let server = match service.server_id {
        Some(id) => Server::find(id).await?.as_ref().map(looks::machine),
        None => None,
    };
    let mut domains = ServiceDomain::query()
        .filter(ServiceDomain::service_id.eq(service.id))
        .filter(ServiceDomain::protocol.eq("http"))
        .get()
        .await?;
    ServiceDomain::by_reach(&mut domains);
    let url = match domains.first() {
        Some(domain) => Some(format!("https://{}/", domain.hostname)),
        None => service.variables().get("ROOT_URL").cloned(),
    };

    Ok(json!({
        "uuid": service.uuid,
        "name": service.name,
        "icon": service.icon,
        "color": service.color,
        "status": service.status,
        "project": project.name,
        "server": server,
        "url": url,
    }))
}
