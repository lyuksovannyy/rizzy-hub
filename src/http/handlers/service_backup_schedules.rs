use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;

use crate::models::Service;

/// `enabled` and `inherits` have no default: a request that forgets one must not switch backups off.
#[laravel::input]
#[validate(authenticated)]
pub struct ServiceBackups {
    pub enabled: bool,
    /// Schedule, hour and number come from the project.
    pub inherits: bool,
    #[validate(required_if_declined(inherits), one_of("daily", "weekly"))]
    pub schedule: Option<String>,
    /// The hour, in the hub's timezone, the nightly window opens.
    #[validate(required_if_declined(inherits), min_value(0), max_value(23))]
    pub hour: Option<i64>,
    #[validate(required_if_declined(inherits), min_value(1), max_value(365))]
    pub keep: Option<i64>,
}

/// A service that goes back to its project's settings keeps its own on record. `updated_at`
/// stays: it says when the containers may have changed, and an older look at them is thrown away.
pub async fn update(service: Service, Valid(form): Valid<ServiceBackups>) -> laravel::Result<Redirect> {
    let changed_at = service.updated_at;
    let enabled_at = match (form.enabled, service.backup_enabled) {
        (true, true) => service.backup_enabled_at,
        (true, false) => Some(laravel::now().timestamp()),
        (false, _) => None,
    };
    let own = (!form.inherits).then_some((form.schedule, form.hour, form.keep));
    let (schedule, hour, keep) = own.unwrap_or_default();

    update!(Service::query().filter(Service::id.eq(service.id)) {
        backup_enabled: form.enabled,
        backup_inherits: form.inherits,
        backup_enabled_at: enabled_at,
        backup_schedule: schedule.unwrap_or(service.backup_schedule),
        backup_hour: hour.unwrap_or(service.backup_hour),
        backup_keep: keep.unwrap_or(service.backup_keep),
        updated_at: changed_at,
    })
    .await?;
    inertia::flash(
        "toast",
        if form.enabled {
            "Saved. Backups are on."
        } else {
            "Saved. Backups are off."
        },
    )?;

    Ok(Redirect::back())
}
