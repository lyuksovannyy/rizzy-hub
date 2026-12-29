use hub_ops::host::Usage;
use hub_ops::{Container, Service, host};
use laravel::auth::Authenticated;
use laravel::config::Section;
use laravel::db::{self, col};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use serde_json::json;

use crate::config::hub::Hub;
use crate::models::{Bookmark, Database, Deployment, HomeWidget, Panel, Project, Server, Service as HubService, User};
use crate::support::displays::{self, Displays};
use crate::support::live_status::LiveStatuses;
use crate::support::looks::AppIcons;
use crate::support::unlock;

/// The startpage: what a New Tab shows after login, before any unlock. Read-only by design.
/// A locked session sees everything except what its hidden widgets would show, and that is
/// left out of the props, not just hidden by the page.
#[laravel::auth::page(home)]
pub async fn show(
    Authenticated(user): Authenticated<User>,
    hub: Section<Hub>,
    session: Session,
    request: Request,
) -> laravel::Result<Page> {
    let widgets = user.widgets();
    let unlocked = unlock::is_active(&session, &request, &hub);
    let reveals = |kinds: &[&str]| unlocked || HomeWidget::reveals(&widgets, kinds);

    let bookmarks = match reveals(&["bookmarks"]) {
        true => Some(
            Bookmark::query()
                .filter(Bookmark::user_id.eq(user.id))
                .order_by(Bookmark::category.asc())
                .order_by(Bookmark::position.asc())
                .order_by(Bookmark::id.asc())
                .get()
                .await?,
        ),
        false => None,
    };
    let panels = match reveals(&["panels"]) {
        true => Some(
            Panel::query()
                .filter(Panel::user_id.eq(user.id))
                .order_by(Panel::id.asc())
                .get()
                .await?,
        ),
        false => None,
    };
    let servers = match reveals(&["servers"]) {
        true => Some(servers(unlocked || HomeWidget::reveals_addresses(&widgets)).await?),
        false => None,
    };
    let (services, services_error) = match reveals(&["services"]) {
        true => match hub.containers().containers().await {
            Ok(containers) => (Some(service_links(&containers).await?), None),
            Err(error) => (Some(Vec::new()), Some(error.to_string())),
        },
        false => (None, None),
    };
    let host = match reveals(&["machine"]) {
        true => Some(host::stats().await),
        false => None,
    };
    let deployments = match reveals(&["deployments"]) {
        true => Some(recent_deployments().await?),
        false => None,
    };

    Ok(inertia::render(
        "Home",
        props! {
            bookmarks,
            panels,
            servers,
            services,
            servicesError => services_error,
            host,
            searchUrl => user.search_template().to_owned(),
            note => reveals(&["notes"]).then(|| user.home_note.clone()).flatten(),
            noteHidden => !reveals(&["notes"]),
            overview => overview(&reveals).await?,
            deployments,
            serverTime => server_time(&hub),
            widgets,
        },
    ))
}

/// The containers that advertise a web address, by the names and icons every other page has for them.
async fn service_links(containers: &[Container]) -> laravel::Result<Vec<Service>> {
    let displays = Displays::load().await?;

    Ok(containers
        .iter()
        .filter(|container| !displays::is_on_trial(&container.name))
        .filter_map(|container| {
            let display = displays.of(&container.name, &container.image, &container.labels);
            Some(Service {
                name: display.name.unwrap_or_else(|| container.name.clone()),
                icon: display.icon,
                logo: display.logo,
                ..container.service()?
            })
        })
        .collect())
}

/// The hub's clock and zone, read once; the page keeps it ticking from there.
fn server_time(hub: &Hub) -> serde_json::Value {
    let now = laravel::now();
    let zone = hub.timezone();
    let local = now.with_time_zone(zone.clone());

    json!({
        "at": now.timestamp().as_millisecond(),
        "zone": zone.iana_name(),
        "offset": local.offset().seconds(),
        "label": local.strftime("%Z").to_string(),
    })
}

async fn servers(addresses: bool) -> laravel::Result<Vec<serde_json::Value>> {
    Ok(Server::query()
        .order_by(Server::name.asc())
        .get()
        .await?
        .into_iter()
        .map(|s| json!({ "uuid": s.uuid, "name": s.name, "icon": s.icon, "color": s.color, "host": addresses.then(|| shown_address(&s)), "status": s.status, "disk": disk_percent(&s), "checkedAt": s.checked_at, "createdAt": s.created_at }))
        .collect())
}

/// How full its disk was when the health watch last looked.
fn disk_percent(server: &Server) -> Option<i64> {
    let (used_bytes, total_bytes) = (server.disk_used_bytes?, server.disk_total_bytes?);

    Some(
        Usage {
            used_bytes,
            total_bytes,
        }
        .percent(),
    )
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

/// The hub's numbers, each one only if a widget that shows it may.
async fn overview(reveals: &impl Fn(&[&str]) -> bool) -> laravel::Result<serde_json::Value> {
    let services = HubService::query().get().await?;
    let mut overview = serde_json::Map::new();

    if reveals(&["projects", "service_counts", "status", "overview"]) {
        overview.insert("services".into(), json!(services.len()));
    }
    if reveals(&["projects", "overview"]) {
        overview.insert("projects".into(), json!(Project::query().count().await?));
    }
    if reveals(&["service_counts"]) {
        let from_git = services.iter().filter(|s| s.source().is_some()).count();
        overview.insert("fromGit".into(), json!(from_git));
        overview.insert("databases".into(), json!(Database::query().count().await?));
    }
    if reveals(&["status", "overview"]) {
        let live = LiveStatuses::load().await?;
        let shown: Vec<_> = services.iter().map(|service| live.of(service)).collect();
        let statuses: Vec<_> = shown.iter().map(|live| live.status.as_str()).collect();
        overview.insert(
            "running".into(),
            json!(statuses.iter().filter(|s| **s == "running").count()),
        );
        // One for each service; the page counts them with the words a project's card has.
        overview.insert("statuses".into(), json!(statuses));
        // The oldest look these numbers rest on, once it is too old to pass for now.
        let stale = shown.iter().filter_map(|s| s.seen.as_ref()).filter(|seen| seen.stale);
        overview.insert("asOf".into(), json!(stale.map(|seen| seen.at).min()));
    }
    if reveals(&["deploys"]) {
        overview.insert("deploysPerDay".into(), json!(deploys_per_day().await?));
    }

    Ok(overview.into())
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

/// The newest ones, then every older failure its service has not got over: one must not drop out
/// because other services deployed since.
async fn recent_deployments() -> laravel::Result<Vec<serde_json::Value>> {
    let mut deployments = Deployment::query()
        .order_by(Deployment::id.desc())
        .limit(8)
        .get()
        .await?;
    if let Some(oldest) = deployments.last() {
        // A later failure of the same service stands for the ones before it.
        let settled = db::table("deployments as later")
            .filter(col("later.service_id").eq(col("deployments.service_id")))
            .filter(col("later.id").gt(col("deployments.id")))
            .filter(col("later.status").is_in(["succeeded", "failed"]));
        let failed = Deployment::query()
            .filter(Deployment::id.lt(oldest.id))
            .filter(Deployment::status.eq("failed"))
            .filter(!db::exists(settled))
            .order_by(Deployment::id.desc())
            .get()
            .await?;
        deployments.extend(failed);
    }
    let ids: Vec<u64> = deployments.iter().map(|d| d.service_id).collect();
    let services = HubService::query().filter(HubService::id.is_in(ids)).get().await?;
    let project_ids: Vec<u64> = services.iter().map(|s| s.project_id).collect();
    let projects = Project::query().filter(Project::id.is_in(project_ids)).get().await?;
    let app_icons = AppIcons::load().await?;
    Ok(deployments
        .iter()
        .filter_map(|deployment| {
            let service = services.iter().find(|s| s.id == deployment.service_id)?;
            Some(json!({
                "id": deployment.id,
                "action": deployment.action,
                "status": deployment.status,
                "created_at": deployment.created_at,
                "service": { "uuid": service.uuid, "name": service.name, "icon": app_icons.or_own(service.id, service.icon.as_deref()), "color": service.color, "project": projects.iter().find(|p| p.id == service.project_id).map(|p| p.name.clone()) },
            }))
        })
        .collect())
}
