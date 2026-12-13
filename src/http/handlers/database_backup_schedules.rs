use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;

use crate::http::handlers::service_backup_schedules::BackupSchedule;
use crate::models::Database;

pub async fn update(mut database: Database, Valid(form): Valid<BackupSchedule>) -> laravel::Result<Redirect> {
    update!(database {
        backup_schedule: &form.schedule,
        backup_keep: form.keep,
        backup_hour: form.hour,
    })
    .await?;
    inertia::flash("toast", "Backup schedule saved.")?;

    Ok(Redirect::back())
}
