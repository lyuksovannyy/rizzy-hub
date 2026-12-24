use laravel::config::Section;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::{Value, json};

use crate::config::hub::Hub;
use crate::http::handlers::app_installs::{self, NewInstall};
use crate::models::{Project, Proxy, Server, Service, ServiceDomain, User};
use crate::support::{authentik, catalog};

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

/// Single sign-on: the Authentik that apps sign in through, and which apps already do.
pub async fn show(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    let mut providers = Vec::new();
    for install in authentik::installs().await? {
        providers.push(service_row(&install).await?);
    }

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
        clients.push(row);
    }
    let missing: Vec<Value> = ["grafana", "forgejo"]
        .into_iter()
        .filter_map(catalog::find)
        .filter(|app| !clients.iter().any(|c| c["kind"] == app.name))
        .map(|app| json!({ "key": app.key, "name": app.name }))
        .collect();

    let mut hosts = vec![json!({ "key": "local", "name": "This machine", "reason": null })];
    for server in Server::placeable().await? {
        let reason = server
            .wireguard_ip()
            .is_none()
            .then(|| format!("{} isn't on the WireGuard network yet", server.name));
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
        props! { providers, clients, missing, hosts, proxies, admin },
    ))
}

/// Installs Authentik with the admin typed on the page; the deploy hook creates that admin
/// once Authentik answers.
pub async fn store(hub: Section<Hub>, Valid(form): Valid<NewSignOn>) -> laravel::Result<Redirect> {
    let app = catalog::find("authentik").expect("Authentik is in the catalog");
    let install = NewInstall {
        server: form.server.clone(),
        hostname: form.hostname.clone(),
        proxy: form.proxy.clone(),
    };
    let admin = admin_variables(&form.username, &form.name, &form.email, &form.password)?;
    app_installs::create_service(&hub, app, &install, &admin)
        .await?
        .deploy(&hub)
        .await?;

    Ok(redirect!(show))
}

/// The first admin as the variables Authentik's deploy hook reads, once the username is one
/// Authentik and a blueprint both take.
pub(crate) fn admin_variables(
    username: &str,
    name: &str,
    email: &str,
    password: &str,
) -> laravel::Result<[(&'static str, String); 4]> {
    let username = username.trim();
    if !username
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '@'))
    {
        invalid!(username => "Use letters, digits, dots, dashes, underscores or @.");
    }
    if username == "akadmin" {
        invalid!(username => "akadmin is Authentik's own recovery account. Pick another name.");
    }
    let [user_key, name_key, email_key, password_key] = authentik::FIRST_ADMIN;

    Ok([
        (user_key, quoted(username)),
        (name_key, quoted(name)),
        (email_key, quoted(email)),
        (password_key, quoted(password)),
    ])
}

/// One `.env` value, read back exactly: the outer quotes are the only ones the reader strips,
/// and a value is one line.
fn quoted(value: &str) -> String {
    format!("\"{}\"", value.replace(['\n', '\r'], " "))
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
        "admin": service.variables().get(authentik::FIRST_ADMIN[0]),
    }))
}
