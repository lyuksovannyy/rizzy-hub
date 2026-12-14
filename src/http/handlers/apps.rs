use laravel::inertia::{self, props};
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::models::{Project, Proxy, Server, Service, ServiceDomain};
use crate::support::catalog::{self, App};

/// One catalog app across every machine: where it runs, and where it could be installed.
pub async fn show(Params(key): Params<String>) -> laravel::Result<Response> {
    let Some(app) = catalog::find(&key) else {
        laravel::abort!(404);
    };
    if app.key == "authentik" {
        return Ok(Redirect::to("/sso").into_response());
    }

    let mut installs = Vec::new();
    for service in Service::query().order_by(Service::name.asc()).get().await? {
        if catalog::of(&service).is_some_and(|found| found.key == app.key) {
            installs.push(service);
        }
    }

    let this_machine = Server::this_machine().await?;
    let mut hosts = vec![host_row(app, "local", this_machine.as_ref(), None, &installs).await?];
    for server in Server::placeable().await? {
        let reason = server
            .wireguard_ip()
            .is_none()
            .then(|| format!("{} isn't on the WireGuard network yet.", server.name));
        hosts.push(host_row(app, &server.uuid.to_string(), Some(&server), reason, &installs).await?);
    }

    let mut proxies = Vec::new();
    for proxy in Proxy::query().order_by(Proxy::id.asc()).get().await? {
        let server = Server::find_or_fail(proxy.server_id).await?;
        proxies.push(json!({ "uuid": proxy.uuid, "server": server.name }));
    }

    Ok(inertia::render("Apps/Show", props! { app, hosts, proxies }).into_response())
}

async fn host_row(
    app: &App,
    key: &str,
    server: Option<&Server>,
    reason: Option<String>,
    installs: &[Service],
) -> laravel::Result<Value> {
    let server_id = server.and_then(Server::placement);
    let mut rows = Vec::new();
    for service in installs.iter().filter(|s| s.server_id == server_id) {
        rows.push(install_row(service).await?);
    }
    let name = match (key, server) {
        ("local", _) => "This machine".to_owned(),
        (_, Some(server)) => server.name.clone(),
        _ => key.to_owned(),
    };

    Ok(json!({
        "key": key,
        "name": name,
        "status": server.map(|s| s.status.clone()),
        "reason": reason,
        "installs": rows,
        "app": app.key,
    }))
}

async fn install_row(service: &Service) -> laravel::Result<Value> {
    let project = Project::find_or_fail(service.project_id).await?;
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
        "url": url,
        "created_at": service.created_at,
    }))
}
