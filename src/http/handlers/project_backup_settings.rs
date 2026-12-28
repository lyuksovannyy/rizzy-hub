use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;

use crate::models::Project;

#[laravel::input]
#[validate(authenticated)]
pub struct ProjectBackups {
    /// Whether new services start with backups on. Those that exist keep their own choice.
    pub enabled: bool,
    #[validate(required, one_of("daily", "weekly"))]
    pub schedule: String,
    #[validate(required, min_value(0), max_value(23))]
    pub hour: i64,
    #[validate(required, min_value(1), max_value(365))]
    pub keep: i64,
}

pub async fn update(mut project: Project, Valid(form): Valid<ProjectBackups>) -> laravel::Result<Redirect> {
    let moved = (form.schedule.as_str(), form.hour) != (project.backup_schedule.as_str(), project.backup_hour);
    let planned_at = match moved {
        true => Some(laravel::now().timestamp()),
        false => project.backup_planned_at,
    };
    update!(project {
        backup_planned_at: planned_at,
        backup_enabled: form.enabled,
        backup_schedule: form.schedule,
        backup_hour: form.hour,
        backup_keep: form.keep,
    })
    .await?;
    inertia::flash("toast", "Backup settings saved.")?;

    Ok(Redirect::back())
}
