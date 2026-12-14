use laravel::config::Section;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde_json::json;

use crate::config::hub::Hub;
use crate::models::{HubBackup, RecoveryKey, S3Destination};
use crate::support::hub_backups;

/// The hub's own backups, its recovery key and what the owner must keep elsewhere.
pub async fn index(hub: Section<Hub>) -> laravel::Result<Page> {
    hub_backups::fail_interrupted(12).await?;
    let backups = HubBackup::query()
        .order_by(HubBackup::id.desc())
        .limit(100)
        .get()
        .await?;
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
    let destinations = destinations.len();

    Ok(inertia::render(
        "Backups/Index",
        props! { backups, recovery_key, schedule, destinations, sheet_outdated },
    ))
}

/// Backs the hub up now.
pub async fn store(hub: Section<Hub>) -> laravel::Result<Redirect> {
    if !hub_backups::is_ready().await? {
        inertia::flash("error", "Create a recovery key and add an S3 destination first.")?;
    } else if hub_backups::busy().await? {
        inertia::flash("error", "A hub backup is already running.")?;
    } else {
        hub_backups::start("manual", Hub::clone(&hub)).await?;
        inertia::flash("toast", "Backing up the hub…")?;
    }

    Ok(Redirect::back())
}
