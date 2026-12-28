use laravel::prelude::*;
use serde_json::{Value, json};

use crate::models::{Backup, Service};
use crate::support::backup_compare;

/// How the backup differs from its service as it is saved now, or why nothing can be restored.
pub async fn show(backup: Backup) -> laravel::Result<Json<Value>> {
    let service = Service::find_or_fail(backup.service_id).await?;

    Ok(Json(match backup_compare::with_service(&backup, &service).await? {
        Ok(comparison) => serde_json::to_value(comparison)?,
        Err(error) => json!({ "error": error }),
    }))
}
