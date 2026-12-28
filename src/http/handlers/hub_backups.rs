use laravel::config::Section;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::config::hub::Hub;
use crate::http::handlers::dump_backups;
use crate::models::{Database, HubBackup, Project, RecoveryKey, S3Destination, Server, Service};
use crate::support::backup_identity::Running;
use crate::support::backup_standing::{self, Board, plan_of_database};
use crate::support::backups;
use crate::support::hub_backups;
use crate::support::lists::ListQuery;
use crate::support::looks::{self, AppIcons};

/// How well every service and database is backed up, the hub's own backups, its recovery key and what the owner
/// must keep elsewhere.
pub async fn index(hub: Section<Hub>, asked: ListQuery) -> laravel::Result<Page> {
    // The page asks again while something is being done, so what was cut off has to end...
    backups::recover().await?;
    let running = hub_backups::busy().await?;
    let key = RecoveryKey::current().await?;
    let destinations = S3Destination::by_priority().await?;
    let sheet_outdated = match &key {
        Some(key) => destinations.iter().any(|d| d.updated_at > key.created_at),
        None => false,
    };

    let recovery_key = key.map(|k| json!({ "id": k.id, "recipient": k.recipient, "createdAt": k.created_at }));
    let schedule = json!({
        "hour": hub.backup_hour,
        "keep": hub.backup_keep,
        "timezone": hub.timezone().iana_name().unwrap_or("UTC"),
    });
    let destinations: Vec<String> = destinations.into_iter().map(|d| d.name).collect();
    let tz = hub.timezone();

    Ok(inertia::render(
        "Backups/Index",
        props! {
            running,
            services => services(&hub).await?,
            this_machine => looks::this_machine().await?,
            hub_report => backup_standing::of_hub(&hub).await?,
            recovery_key,
            schedule,
            destinations,
            sheet_outdated,
            backups => inertia::lazy(async move || {
                dump_backups::page(&asked, "hub-backups", "hub_backups", HubBackup::query(), &tz).await
            }),
        },
    ))
}

/// Every service with a volume of its own, those that want backups while nobody can tell what they
/// have, and every database the hub runs on its own.
async fn services(hub: &Hub) -> laravel::Result<Vec<Value>> {
    let board = Board::load(&hub.timezone()).await?;
    let app_icons = AppIcons::load().await?;
    let projects = Project::query().get().await?;
    let servers = Server::query().get().await?;
    let mut rows = Vec::new();

    for service in Service::query().order_by(Service::name.asc()).get().await? {
        let running = Running::of(&service).await?;
        let Some(plan) = board.plan(&service) else {
            continue;
        };
        let has_data = match &running {
            Ok(running) => !running.stack.backed_up_volumes().is_empty(),
            Err(_) => plan.enabled && !service.is_blank(),
        };
        if !has_data {
            continue;
        }
        let project = projects.iter().find(|project| project.id == service.project_id);
        let server = service
            .server_id
            .and_then(|id| servers.iter().find(|server| server.id == id));
        let report = board.judge(&service, &running);
        rows.push(json!({
            "kind": "service",
            "engine": null,
            "uuid": service.uuid,
            "name": service.name,
            "icon": app_icons.or_own(service.id, service.icon.as_deref()),
            "color": service.color,
            "project": project.map(|project| json!({ "uuid": project.uuid, "name": project.name })),
            "server": server.map(looks::machine),
            "schedule": plan.schedule(),
            "hour": plan.settings.hour,
            "needs_attention": report.standing.needs_attention(),
            "report": report,
            "good": board.good(&service),
            "busy": board.is_busy(&service),
            "backing_up": board.is_backing_up(&service),
        }));
    }

    let databases = Database::query()
        .filter(Database::service_id.is_null())
        .order_by(Database::name.asc())
        .get()
        .await?;
    for database in databases {
        let plan = plan_of_database(&database);
        let project = projects.iter().find(|project| project.id == database.project_id);
        let server = database
            .server_id
            .and_then(|id| servers.iter().find(|server| server.id == id));
        let report = board.judge_database(&database);
        rows.push(json!({
            "kind": "database",
            "engine": database.engine_label(),
            "uuid": database.uuid,
            "name": database.name,
            "icon": database.kind().map(|engine| format!("brand:{}", engine.brand())),
            "color": null,
            "project": project.map(|project| json!({ "uuid": project.uuid, "name": project.name })),
            "server": server.map(looks::machine),
            "schedule": plan.schedule(),
            "hour": plan.settings.hour,
            "needs_attention": report.standing.needs_attention(),
            "report": report,
            "good": board.good_dumps(&database),
            "busy": board.is_database_busy(&database),
            "backing_up": board.is_dumping(&database),
        }));
    }

    Ok(rows)
}

/// Backs the hub up now.
pub async fn store(hub: Section<Hub>) -> laravel::Result<Redirect> {
    if !hub_backups::is_ready().await? {
        inertia::flash("error", "Create a recovery key and add an S3 destination first.")?;
    } else if hub_backups::start("manual", Hub::clone(&hub)).await?.is_some() {
        inertia::flash("toast", "Backing up the hub…")?;
    } else {
        inertia::flash("error", "A hub backup is already running.")?;
    }

    Ok(Redirect::back())
}
