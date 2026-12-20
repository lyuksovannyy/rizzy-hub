use hub_ops::{Containers, Service, host};
use laravel::auth::Authenticated;
use laravel::config::Section;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use serde_json::json;

use crate::config::hub::Hub;
use crate::models::{Bookmark, Database, Deployment, Panel, Project, Server, Service as HubService, User};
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
        .map(|s| json!({ "uuid": s.uuid, "name": s.name, "host": shown_address(&s), "status": s.status, "checkedAt": s.checked_at, "createdAt": s.created_at }))
        .collect();

    let (services, services_error) = match Containers::local().containers().await {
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

/// The address to show for a server. The hub reaches its own machine by a name that only
/// means something inside its container, so that row shows what the last check found instead.
fn shown_address(server: &Server) -> String {
    if !server.local {
        return server.host.clone();
    }

    server
        .preflight_report()
        .and_then(|report| report.address)
        .filter(|address| Some(address) != server.wg_address.as_ref())
        .unwrap_or_else(|| "this machine".to_owned())
}

async fn overview() -> laravel::Result<serde_json::Value> {
    let services = HubService::query().get().await?;
    let count = |status: &str| services.iter().filter(|s| s.status == status).count();
    let from_git = services.iter().filter(|s| s.repository.is_some()).count();
    Ok(json!({
        "projects": Project::query().count().await?,
        "services": services.len(),
        "fromGit": from_git,
        "databases": Database::query().count().await?,
        "running": count("running"),
        "failed": count("failed"),
        "deploysPerDay": deploys_per_day().await?,
    }))
}

/// Deploys started on each of the last 14 days, oldest first; today is the last entry.
async fn deploys_per_day() -> laravel::Result<Vec<u64>> {
    const DAYS: i64 = 14;
    let now = Timestamp::now();
    let since = now - (DAYS * 24).hours();
    let mut days = vec![0; DAYS as usize];
    for deployment in Deployment::query()
        .filter(Deployment::created_at.ge(since))
        .get()
        .await?
    {
        let age = (now.as_second() - deployment.created_at.as_second()) / 86_400;
        if let Some(day) = (DAYS - 1).checked_sub(age).and_then(|i| days.get_mut(i as usize)) {
            *day += 1;
        }
    }
    Ok(days)
}

async fn recent_deployments() -> laravel::Result<Vec<serde_json::Value>> {
    let deployments = Deployment::query()
        .order_by(Deployment::id.desc())
        .limit(8)
        .get()
        .await?;
    let ids: Vec<u64> = deployments.iter().map(|d| d.service_id).collect();
    let services = HubService::query().filter(HubService::id.is_in(ids)).get().await?;
    let project_ids: Vec<u64> = services.iter().map(|s| s.project_id).collect();
    let projects = Project::query().filter(Project::id.is_in(project_ids)).get().await?;
    Ok(deployments
        .iter()
        .filter_map(|deployment| {
            let service = services.iter().find(|s| s.id == deployment.service_id)?;
            Some(json!({
                "id": deployment.id,
                "action": deployment.action,
                "status": deployment.status,
                "created_at": deployment.created_at,
                "service": { "uuid": service.uuid, "name": service.name, "project": projects.iter().find(|p| p.id == service.project_id).map(|p| p.name.clone()) },
            }))
        })
        .collect())
}
