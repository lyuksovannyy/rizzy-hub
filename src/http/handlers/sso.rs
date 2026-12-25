use std::collections::BTreeMap;

use laravel::config::Section;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::{Value, json};

use crate::config::hub::Hub;
use crate::http::handlers::app_installs::{self, NewInstall};
use crate::models::{PendingAdmin, Project, Proxy, Server, Service, ServiceDomain, SetupState, User};
use crate::support::{authentik, authentik_setup, catalog, deploys};

#[laravel::input]
#[validate(authenticated)]
pub struct NewSignOn {
    /// `local`, or a server's UUID.
    #[validate(required, max_length(36))]
    pub server: String,
    #[validate(max_length(253))]
    pub hostname: Option<String>,
    pub proxy: Option<String>,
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

/// Single sign-on: the Authentik that apps sign in through, and which apps already do.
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

    let mut clients = Vec::new();
    for service in Service::query().order_by(Service::name.asc()).get().await? {
        let Some(kind) = authentik::Client::of(&service) else {
            continue;
        };
        let mut row = service_row(&service).await?;
        row["kind"] = json!(kind.label());
        row["linked"] = json!(match service.authentik_id {
            Some(id) => Service::find(id).await?.map(|s| s.uuid),
            None => None,
        });
        row["stranded"] = json!(authentik::is_stranded(&service));
        clients.push(row);
    }
    let missing: Vec<Value> = ["grafana", "forgejo"]
        .into_iter()
        .filter_map(catalog::find)
        .filter(|app| !clients.iter().any(|c| c["kind"] == app.name))
        .map(|app| json!({ "key": app.key, "name": app.name }))
        .collect();

    let app = catalog::find("authentik").expect("Authentik is in the catalog");
    let this_machine = Server::this_machine().await?;
    let mut hosts = vec![json!({
        "key": "local",
        "name": this_machine.as_ref().map_or("This machine", |server| server.name.as_str()),
        "reason": catalog::unfit(app, this_machine.as_ref()),
    })];
    for server in Server::placeable().await? {
        let reason = catalog::unfit(app, Some(&server));
        hosts.push(json!({ "key": server.uuid, "name": server.name, "reason": reason }));
    }
    let mut proxies = Vec::new();
    for proxy in Proxy::query().order_by(Proxy::id.asc()).get().await? {
        let server = Server::find_or_fail(proxy.server_id).await?;
        proxies.push(json!({ "uuid": proxy.uuid, "server": server.name }));
    }
    let admin = json!({
        "name": user.name,
        "username": username_for(&user.email),
        "email": user.email,
    });

    Ok(inertia::render(
        "Sso/Show",
        props! {
            providers,
            clients,
            missing,
            hosts,
            proxies,
            admin,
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
pub async fn store(hub: Section<Hub>, Valid(form): Valid<NewSignOn>) -> laravel::Result<Redirect> {
    let app = catalog::find("authentik").expect("Authentik is in the catalog");
    let install = NewInstall {
        server: form.server.clone(),
        hostname: form.hostname.clone(),
        proxy: form.proxy.clone(),
    };
    let admin = checked_admin(&form.username, &form.name, &form.email, &form.password)?;
    let created = app_installs::create_service(&hub, app, &install, &[], Some(admin)).await?;
    created.deploy(&hub).await?;

    Ok(redirect!(show))
}

/// Finishes a setup that never ended, with a newly typed admin. Only possible while nobody uses
/// that Authentik; afterwards the hub has no way to add or reset an admin.
pub async fn update(
    hub: Section<Hub>,
    service: Service,
    Valid(form): Valid<AdminAccount>,
) -> laravel::Result<Redirect> {
    if !authentik::is_authentik(&service) {
        laravel::abort!(404);
    }
    let admin = checked_admin(&form.username, &form.name, &form.email, &form.password)?;
    if deploys::busy(&service).await? {
        inertia::flash("error", "Authentik is being deployed. Try again when it's done.")?;
        return Ok(redirect!(show));
    }
    if let Err(reason) = authentik_setup::finish(&hub, &service, admin).await? {
        inertia::flash("error", reason)?;
    }

    Ok(redirect!(show))
}

/// The typed admin, once the username is one Authentik takes and nobody else's.
fn checked_admin(username: &str, name: &str, email: &str, password: &str) -> laravel::Result<PendingAdmin> {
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
    })
}

/// A username suggestion from an email address: its part before the @.
fn username_for(email: &str) -> String {
    email.split('@').next().unwrap_or_default().to_owned()
}

async fn service_row(service: &Service) -> laravel::Result<Value> {
    let project = Project::find_or_fail(service.project_id).await?;
    let server = match service.server_id {
        Some(id) => Server::find(id).await?.map(|s| s.name),
        None => None,
    };
    let domain = ServiceDomain::query()
        .filter(ServiceDomain::service_id.eq(service.id))
        .order_by(ServiceDomain::hostname.asc())
        .first()
        .await?;
    let url = match domain {
        Some(domain) => Some(format!("https://{}/", domain.hostname)),
        None => service.variables().get("ROOT_URL").cloned(),
    };

    Ok(json!({
        "uuid": service.uuid,
        "name": service.name,
        "status": service.status,
        "project": project.name,
        "server": server,
        "url": url,
    }))
}
