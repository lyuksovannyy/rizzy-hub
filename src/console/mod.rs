mod backup_plans;
mod hub_backup;
mod hub_restore;
mod sso_off;

use laravel::config::Section;
use laravel::schedule::{self, Schedule};
use laravel::time::ToSpan;

use crate::config::hub::Hub;
use crate::models::{Database, Notification};
use crate::support::{
    agents, authentik_setup, backup_removals, backups, cleanups, database_backups, databases, deploys, health_watch,
    hub_backups, image_updates, notifications, proxies, s3_checks, sso_wiring,
};

/// Run by the `rizzy-hub-scheduler` unit (`schedule:work`). Certificate renewals and other
/// recurring hub work belong here too.
#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule.use_cache("database");

    schedule
        .call(back_up_due)
        .name("backups")
        .every_fifteen_minutes()
        .without_overlapping_for(12.hours());

    schedule
        .call(check_backup_storage)
        .name("backup-storage")
        .every_fifteen_minutes()
        .without_overlapping_for(1.hours());

    schedule
        .call(delete_removed_backups)
        .name("backup-removals")
        .every_five_minutes()
        .without_overlapping_for(1.hours());

    schedule
        .call(renew_certificates)
        .name("certificates")
        .daily_at("04:30")
        .without_overlapping_for(2.hours());

    schedule
        .call(link_agents)
        .name("t3-links")
        .hourly()
        .without_overlapping_for(1.hours());

    // A typed admin password is kept only while a setup runs...
    schedule
        .call(settle_authentik_setups)
        .name("authentik-setups")
        .every_five_minutes()
        .without_overlapping_for(10.minutes());

    schedule
        .call(resume_wirings)
        .name("sign-ins")
        .every_five_minutes()
        .without_overlapping_for(1.hours());

    schedule
        .call(recover_operations)
        .name("cut-off-work")
        .every_minute()
        .without_overlapping_for(5.minutes());

    schedule
        .call(watch_health)
        .name("health")
        .every_five_minutes()
        .without_overlapping_for(15.minutes());

    schedule
        .call(send_undelivered)
        .name("notifications")
        .every_minute()
        .without_overlapping_for(15.minutes());

    // Both are done once a night and find out for themselves whether their hour has come.
    schedule
        .call(update_images)
        .name("image-updates")
        .every_fifteen_minutes()
        .without_overlapping_for(6.hours());

    schedule
        .call(clean_up)
        .name("cleanup")
        .every_fifteen_minutes()
        .without_overlapping_for(2.hours());
}

/// Ends Authentik setups that were cut off, which forgets the admin password typed for them.
pub async fn settle_authentik_setups() -> laravel::Result<()> {
    authentik_setup::settle_unfinished().await
}

/// Goes on connecting things to Authentik where a stopped hub process left off.
pub async fn resume_wirings(hub: Section<Hub>) -> laravel::Result<()> {
    sso_wiring::resume(&hub).await
}

/// Fails what a stopped hub process left behind, so its owner hears of it without opening a page.
pub async fn recover_operations() -> laravel::Result<()> {
    deploys::recover().await?;
    backups::recover().await?;
    database_backups::recover().await?;
    hub_backups::recover().await?;
    for mut database in Database::query().get().await? {
        databases::recover(&mut database).await?;
    }

    Ok(())
}

/// Looks at every machine, its containers, the hub's certificates and what should be backed up.
pub async fn watch_health(hub: Section<Hub>) -> laravel::Result<()> {
    health_watch::watch(&hub).await
}

/// Tries again what a channel didn't take, and forgets old notifications.
pub async fn send_undelivered() -> laravel::Result<()> {
    notifications::retry().await?;

    Notification::prune().await
}

/// Asks the S3 destinations once a night whether they take backups, and a silent one every hour.
pub async fn check_backup_storage(hub: Section<Hub>) -> laravel::Result<()> {
    s3_checks::check_due(&hub).await
}

/// Deletes the backups of services that were removed with them, where a stopped hub process left off.
pub async fn delete_removed_backups() -> laravel::Result<()> {
    backup_removals::resume().await
}

/// Links T3 Code instances that came up since, and keeps idle links from expiring.
pub async fn link_agents(hub: Section<Hub>) -> laravel::Result<()> {
    agents::pair(&hub).await
}

/// Renews wildcard certificates and the proxies' local ones before they expire.
pub async fn renew_certificates(hub: Section<Hub>) -> laravel::Result<()> {
    proxies::renew_certificates(&hub).await
}

/// Backs up the hub, then every managed database and every service whose schedule says it is
/// due, one after the other, so two services on the same machine never stop at once.
pub async fn back_up_due(hub: Section<Hub>) -> laravel::Result<()> {
    if !backups::has_destinations().await? {
        return Ok(());
    }
    let tz = hub.timezone();

    if hub_backups::is_due(&hub).await?
        && let Some(backup) = hub_backups::claim("schedule").await?
    {
        hub_backups::run(backup.id, Hub::clone(&hub)).await?;
    }

    for database in database_backups::due(&tz).await? {
        let Some(backup) = database_backups::claim(&database, "schedule").await? else {
            continue;
        };
        database_backups::run(backup.id, Hub::clone(&hub)).await?;
    }

    for service in backups::due(&tz).await? {
        let Some(backup) = backups::claim(&service, "schedule").await? else {
            continue;
        };
        backups::run(backup.id, Hub::clone(&hub)).await?;
    }

    Ok(())
}

/// Looks for newer images of the containers that ask for them, and installs them.
pub async fn update_images(hub: Section<Hub>) -> laravel::Result<()> {
    image_updates::run_due(&hub).await
}

/// Deletes old images and what operations left behind, by the settings on Settings > Maintenance.
pub async fn clean_up(hub: Section<Hub>) -> laravel::Result<()> {
    cleanups::run_due(&hub).await
}
