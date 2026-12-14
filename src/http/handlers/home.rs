use hub_ops::{Podman, Service, host};
use laravel::auth::Authenticated;
use laravel::config::Section;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde_json::json;

use crate::config::hub::Hub;
use crate::models::{Bookmark, Deployment, Panel, Project, Server, Service as HubService, User};
use crate::support::unlock;

/// The startpage: what a New Tab shows after login, before any unlock. Read-only by design.
#[laravel::auth::page(home)]
pub async fn show(
    Authenticated(user): Authenticated<User>,
    hub: Section<Hub>,
    session: Session,
    request: Request,
) -> laravel::Result<Page> {
    let bookmarks = Bookmark::query()
        .filter(Bookmark::user_id.eq(user.id))
        .order_by(Bookmark::category.asc())
        .order_by(Bookmark::position.asc())
        .order_by(Bookmark::id.asc())
        .get()
        .await?;
    let panels = Panel::query()
        .filter(Panel::user_id.eq(user.id))
        .order_by(Panel::id.asc())
        .get()
        .await?;
    let servers: Vec<_> = Server::query()
        .order_by(Server::name.asc())
        .get()
        .await?
        .into_iter()
        .map(|s| json!({ "uuid": s.uuid, "name": s.name, "host": s.host, "status": s.status, "checkedAt": s.checked_at }))
        .collect();

    let (services, services_error) = match Podman::local().containers().await {
        Ok(containers) => (
            containers.iter().filter_map(|c| c.service()).collect::<Vec<Service>>(),
            None,
        ),
        Err(error) => (Vec::new(), Some(error.to_string())),
    };

    // Projects and deploys are hub data, so the startpage only shows them while unlocked.
    let unlocked = unlock::active_until(&session, request.cookie(unlock::COOKIE).as_deref(), &hub).is_some();
    let (overview, deployments) = if unlocked {
        (Some(overview().await?), Some(recent_deployments().await?))
    } else {
        (None, None)
    };

    Ok(inertia::render(
        "Home",
        props! {
            bookmarks,
            panels,
            servers,
            services,
            servicesError => services_error,
            host => host::stats().await,
            searchUrl => user.search_template().to_owned(),
            widgets => user.widgets(),
            note => user.home_note.clone(),
            overview,
            deployments,
        },
    ))
}

async fn overview() -> laravel::Result<serde_json::Value> {
    let services = HubService::query().get().await?;
    let count = |status: &str| services.iter().filter(|s| s.status == status).count();
    Ok(json!({
        "projects": Project::query().count().await?,
        "services": services.len(),
        "running": count("running"),
        "failed": count("failed"),
    }))
}

async fn recent_deployments() -> laravel::Result<Vec<serde_json::Value>> {
    let deployments = Deployment::query()
        .order_by(Deployment::id.desc())
        .limit(8)
        .get()
        .await?;
    let ids: Vec<u64> = deployments.iter().map(|d| d.service_id).collect();
    let services = HubService::query().filter(HubService::id.is_in(ids)).get().await?;
    Ok(deployments
        .iter()
        .filter_map(|deployment| {
            let service = services.iter().find(|s| s.id == deployment.service_id)?;
            Some(json!({
                "id": deployment.id,
                "action": deployment.action,
                "status": deployment.status,
                "created_at": deployment.created_at,
                "service": { "uuid": service.uuid, "name": service.name },
            }))
        })
        .collect())
}
