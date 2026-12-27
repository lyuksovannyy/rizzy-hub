use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;

use crate::models::Database;

#[laravel::input]
#[validate(authenticated)]
pub struct BackupSchedule {
    #[validate(required, one_of("daily", "weekly", "off"))]
    pub schedule: String,
    #[validate(required, min_value(1), max_value(365))]
    pub keep: i64,
    /// The hour, in the hub's timezone, the nightly window opens.
    #[serde(default = "night")]
    #[validate(min_value(0), max_value(23))]
    pub hour: i64,
}

fn night() -> i64 {
    3
}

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
