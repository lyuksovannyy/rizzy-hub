//! Whether a service is backed up by itself, when, and how many backups stay. Three levels: the
//! constants in `config::backups`, the project's copy of them, and the service, which follows its
//! project or has its own. `plan_of` is the only reader of a service's own columns.

use std::collections::HashMap;

use laravel::db::{self, col};
use laravel::time::Timestamp;
use serde::Serialize;

use crate::models::{Backup, Project, Service};

/// When and how many.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Settings {
    /// `daily` or `weekly`.
    pub schedule: String,
    pub hour: i64,
    pub keep: i64,
}

impl Settings {
    pub fn of(project: &Project) -> Self {
        Self {
            schedule: project.backup_schedule.clone(),
            hour: project.backup_hour,
            keep: project.backup_keep,
        }
    }

    /// The service's own, which stay on record while it follows its project.
    pub fn own(service: &Service) -> Self {
        Self {
            schedule: service.backup_schedule.clone(),
            hour: service.backup_hour,
            keep: service.backup_keep,
        }
    }
}

/// What counts for a service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Plan {
    pub enabled: bool,
    pub inherits: bool,
    #[serde(flatten)]
    pub settings: Settings,
    /// Since when it is this plan: switched on, and with this schedule and hour. None when nobody
    /// noted it.
    #[serde(skip)]
    pub since: Option<Timestamp>,
}

impl Plan {
    /// How often, in one word: `off`, `daily` or `weekly`.
    pub fn schedule(&self) -> &str {
        if self.enabled { &self.settings.schedule } else { "off" }
    }

    /// Whether the nights of the other one are not this one's.
    pub fn moved_from(&self, before: &Self) -> bool {
        let when = |plan: &Self| (plan.settings.schedule.clone(), plan.settings.hour);

        when(self) != when(before)
    }
}

/// `project` is the service's own.
pub fn plan_of(service: &Service, project: &Project) -> Plan {
    let plan = plan(
        project,
        service.backup_enabled,
        service.backup_inherits,
        &service.backup_schedule,
        service.backup_hour,
        service.backup_keep,
    );
    let of_project = project.backup_planned_at.filter(|_| plan.inherits);

    Plan {
        since: service.backup_enabled_at.max(service.backup_planned_at).max(of_project),
        ..plan
    }
}

fn plan(project: &Project, enabled: bool, inherits: bool, schedule: &str, hour: i64, keep: i64) -> Plan {
    let settings = if inherits {
        Settings::of(project)
    } else {
        Settings {
            schedule: schedule.to_owned(),
            hour,
            keep,
        }
    };

    Plan {
        enabled,
        inherits,
        settings,
        since: None,
    }
}

pub async fn load(service: &Service) -> laravel::Result<Plan> {
    let project = Project::find_or_fail(service.project_id).await?;

    Ok(plan_of(service, &project))
}

/// A service's own columns, without the Compose file a whole row brings.
#[derive(db::FromRow)]
struct Own {
    id: u64,
    backup_enabled: bool,
    backup_inherits: bool,
    backup_schedule: String,
    backup_hour: i64,
    backup_keep: i64,
}

/// The plan of every service in a project, by its id.
pub async fn in_project(project: &Project) -> laravel::Result<HashMap<u64, Plan>> {
    let services: Vec<Own> = db::table("services")
        .select([
            "id",
            "backup_enabled",
            "backup_inherits",
            "backup_schedule",
            "backup_hour",
            "backup_keep",
        ])
        .filter(col("project_id").eq(project.id))
        .get()
        .await?;

    Ok(services
        .into_iter()
        .map(|own| {
            let plan = plan(
                project,
                own.backup_enabled,
                own.backup_inherits,
                &own.backup_schedule,
                own.backup_hour,
                own.backup_keep,
            );
            (own.id, plan)
        })
        .collect())
}

/// Of each project, how many of those backups every service has that follows its settings.
pub async fn followers() -> laravel::Result<HashMap<u64, Vec<usize>>> {
    let following: Vec<(u64, u64)> = db::table("services")
        .filter(col("backup_inherits").eq(true))
        .select(["id", "project_id"])
        .get()
        .await?;
    let ids: Vec<u64> = following.iter().map(|(service, _)| *service).collect();
    let kept = kept(&ids).await?;
    let mut followers: HashMap<u64, Vec<usize>> = HashMap::new();
    for (service, project) in following {
        followers
            .entry(project)
            .or_default()
            .push(kept.get(&service).copied().unwrap_or_default());
    }

    Ok(followers)
}

/// How many backups count towards the number to keep, by service. One without any is missing.
pub async fn kept(services: &[u64]) -> laravel::Result<HashMap<u64, usize>> {
    let owners: Vec<u64> = Backup::query()
        .filter(Backup::service_id.is_in(services.to_vec()))
        .filter(Backup::is_good() & Backup::was_made_here())
        .pluck(Backup::service_id)
        .await?;
    let mut kept = HashMap::new();
    for service in owners {
        *kept.entry(service).or_default() += 1;
    }

    Ok(kept)
}
