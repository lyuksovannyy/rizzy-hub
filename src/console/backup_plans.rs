use laravel::console::{Console, command};
use laravel::db::{self, col};

use crate::models::{Project, Service};
use crate::support::backup_plans::{Settings, plan_of};

/// A service as it was before backups were something to opt into.
#[derive(db::FromRow)]
struct Before {
    id: u64,
    uuid: String,
    name: String,
    project: String,
    backup_schedule: String,
    backup_hour: i64,
    backup_keep: i64,
}

/// List how each service is backed up, and how many backups it has.
///
/// Reads a database from before the opt-in as well (run it before `migrate`), so an update can be
/// compared with what it found.
#[command("hub:backup-plans")]
pub async fn backup_plans(console: &mut Console) -> laravel::Result<()> {
    let opt_in = db::default_connection()?
        .schema()
        .has_columns("services", ["backup_enabled", "backup_inherits"])
        .await?;
    let mut rows = Vec::new();
    if opt_in {
        for service in Service::query().order_by(Service::id.asc()).get().await? {
            let project = Project::find_or_fail(service.project_id).await?;
            let plan = plan_of(&service, &project);
            let about = [service.uuid.to_string(), project.name, service.name];
            rows.push(
                row(
                    service.id,
                    about,
                    plan.enabled,
                    yes_or_no(plan.inherits),
                    &plan.settings,
                )
                .await?,
            );
        }
    } else {
        let services: Vec<Before> = db::table("services")
            .join("projects", col("projects.id").eq(col("services.project_id")))
            .select((
                col("services.id"),
                col("services.uuid"),
                col("services.name"),
                col("projects.name").alias("project"),
                col("services.backup_schedule"),
                col("services.backup_hour"),
                col("services.backup_keep"),
            ))
            .order_by("services.id")
            .get()
            .await?;
        for service in services {
            let enabled = service.backup_schedule != "off";
            let settings = Settings {
                schedule: service.backup_schedule,
                hour: service.backup_hour,
                keep: service.backup_keep,
            };
            let about = [service.uuid, service.project, service.name];
            rows.push(row(service.id, about, enabled, "-", &settings).await?);
        }
    }

    console.table(
        [
            "Service", "Project", "Name", "Enabled", "Inherits", "Schedule", "Hour", "Keep", "Good", "All",
        ],
        rows,
    );

    Ok(())
}

async fn row(
    id: u64,
    [uuid, project, name]: [String; 3],
    enabled: bool,
    inherits: &str,
    settings: &Settings,
) -> laravel::Result<[String; 10]> {
    let all = db::table("backups").filter(col("service_id").eq(id));
    let good = all.clone().filter(col("status").eq("succeeded"));

    Ok([
        uuid,
        project,
        name,
        yes_or_no(enabled).into(),
        inherits.into(),
        settings.schedule.clone(),
        settings.hour.to_string(),
        settings.keep.to_string(),
        good.count().await?.to_string(),
        all.count().await?.to_string(),
    ])
}

fn yes_or_no(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}
