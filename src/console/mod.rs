use laravel::config::Section;
use laravel::schedule::{self, Schedule};
use laravel::time::ToSpan;

use crate::config::hub::Hub;
use crate::support::backups;

/// Run by the `rizzy-hub-scheduler` unit (`schedule:work`). Certificate renewals and other
/// recurring hub work belong here too.
#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule.use_cache("database");

    schedule
        .call(back_up_due_services)
        .name("backups")
        .every_fifteen_minutes()
        .without_overlapping_for(12.hours());
}

/// Backs up every service whose schedule says it is due, one after the other, so two services
/// on the same machine never stop at once.
pub async fn back_up_due_services(hub: Section<Hub>) -> laravel::Result<()> {
    if !backups::has_destinations().await? {
        return Ok(());
    }

    for service in backups::due().await? {
        if backups::busy(&service).await? {
            continue;
        }
        let backup = backups::create(&service, "schedule").await?;
        backups::run(backup.id, Hub::clone(&hub)).await?;
    }

    Ok(())
}
