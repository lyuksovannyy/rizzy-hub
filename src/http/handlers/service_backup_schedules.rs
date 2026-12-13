use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;

use crate::models::Service;

#[laravel::input]
#[validate(authenticated)]
pub struct BackupSchedule {
    #[validate(required, one_of("daily", "weekly", "off"))]
    pub schedule: String,
    #[validate(required, min_value(1), max_value(365))]
    pub keep: i64,
}

pub async fn update(mut service: Service, Valid(form): Valid<BackupSchedule>) -> laravel::Result<Redirect> {
    update!(service {
        backup_schedule: &form.schedule,
        backup_keep: form.keep,
    })
    .await?;
    inertia::flash("toast", "Backup schedule saved.")?;

    Ok(Redirect::back())
}
