use laravel::config::Section;
use laravel::console::{Console, command};

use crate::config::hub::Hub;
use crate::models::HubBackup;
use crate::support::hub_backups;

/// Back the hub itself up now: database, keys and APP_KEY, sealed with the recovery key.
#[command("hub:backup")]
pub async fn back_up_hub(hub: Section<Hub>, console: &mut Console) -> laravel::Result<u8> {
    if !hub_backups::is_ready().await? {
        console.error("Create a recovery key and add an S3 destination first (Backups page).");
        return Ok(1);
    }

    let Some(backup) = hub_backups::claim("manual").await? else {
        console.error("A hub backup is already running.");
        return Ok(1);
    };
    console.step("Backing up the hub…");
    hub_backups::run(backup.id, Hub::clone(&hub)).await?;

    let backup = HubBackup::find_or_fail(backup.id).await?;
    console.line(backup.log.clone().unwrap_or_default());
    if backup.status == "succeeded" {
        console.success(format!("Stored as {}", backup.key));
        Ok(0)
    } else {
        console.error("The hub backup failed.");
        Ok(1)
    }
}
