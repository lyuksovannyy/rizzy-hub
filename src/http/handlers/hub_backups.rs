use laravel::config::Section;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde_json::json;

use crate::config::hub::Hub;
use crate::http::handlers::dump_backups;
use crate::models::{HubBackup, RecoveryKey, S3Destination};
use crate::support::hub_backups;
use crate::support::lists::ListQuery;

/// The hub's own backups, its recovery key and what the owner must keep elsewhere.
pub async fn index(hub: Section<Hub>, asked: ListQuery) -> laravel::Result<Page> {
    let running = hub_backups::busy().await?;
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
    let destinations: Vec<String> = destinations.into_iter().map(|d| d.name).collect();
    let tz = hub.timezone();

    Ok(inertia::render(
        "Backups/Index",
        props! {
            running,
            recovery_key,
            schedule,
            destinations,
            sheet_outdated,
            backups => inertia::lazy(async move || {
                dump_backups::page(&asked, "hub-backups", "hub_backups", HubBackup::query(), &tz).await
            }),
        },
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
