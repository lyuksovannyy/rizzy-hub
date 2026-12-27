use std::collections::{HashMap, HashSet};

use laravel::prelude::*;
use serde_json::{Value, json};

use crate::models::{Database, Project, Server, Service, ServiceDomain};
use crate::support::looks::AppIcons;

/// Everything the owner named, for the panel's search: the browser matches what is typed, so it asks once.
pub async fn show() -> laravel::Result<Json<Value>> {
    let projects = Project::query().order_by(Project::name.asc()).get().await?;
    let services = Service::query().order_by(Service::name.asc()).get().await?;
    let servers = Server::query().order_by(Server::name.asc()).get().await?;
    let databases = Database::query().order_by(Database::name.asc()).get().await?;
    // The `.internal` names the hub attached itself lead to a service that is listed anyway.
    let domains = ServiceDomain::query()
        .filter(ServiceDomain::managed.eq(false))
        .order_by(ServiceDomain::hostname.asc())
        .get()
        .await?;

    let app_icons = AppIcons::load().await?;
    let project_names: HashMap<u64, &str> = projects.iter().map(|p| (p.id, p.name.as_str())).collect();
    let by_id: HashMap<u64, &Service> = services.iter().map(|service| (service.id, service)).collect();
    let project = |id: u64| project_names.get(&id).copied().unwrap_or_default();

    let mut hits: Vec<Value> = Vec::new();
    hits.extend(services.iter().map(|service| {
        json!({
            "kind": "service",
            "title": service.name,
            "place": project(service.project_id),
            "href": format!("/services/{}", service.uuid),
            "summary": service.summary,
            "icon": app_icons.or_own(service.id, service.icon.as_deref()),
            "color": service.color,
        })
    }));
    hits.extend(projects.iter().map(|project| {
        json!({
            "kind": "project",
            "title": project.name,
            "place": "",
            "href": format!("/projects/{}", project.uuid),
            "summary": project.summary,
            "icon": project.icon,
            "color": project.color,
        })
    }));
    hits.extend(databases.iter().map(|database| {
        json!({
            "kind": "database",
            "title": database.name,
            "place": project(database.project_id),
            "href": format!("/databases/{}", database.uuid),
        })
    }));
    hits.extend(servers.iter().map(|server| {
        json!({
            "kind": "server",
            "title": server.name,
            "place": match &server.wg_address {
                Some(address) => format!("{} · {address}", server.host),
                None => server.host.clone(),
            },
            "href": format!("/servers/{}", server.uuid),
            "icon": server.icon,
            "color": server.color,
        })
    }));
    // A name may answer on several ports.
    let mut listed = HashSet::new();
    let domains = domains
        .iter()
        .filter(|domain| listed.insert((domain.hostname.as_str(), domain.service_id)));
    hits.extend(domains.map(|domain| {
        let service = domain.service_id.and_then(|id| by_id.get(&id));
        json!({
            "kind": "host",
            "title": domain.hostname,
            "place": service.map_or("Outside route", |service| service.name.as_str()),
            "href": match service {
                Some(service) => format!("/services/{}?tab=domains", service.uuid),
                None => format!("/hosts?hosts.q={}", domain.hostname),
            },
        })
    }));

    Ok(Json(json!({ "hits": hits })))
}
