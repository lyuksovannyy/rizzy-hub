use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;

use crate::models::S3Destination;

/// Writes and deletes a small object to prove the endpoint, bucket and keys work.
pub async fn store(destination: S3Destination) -> laravel::Result<Redirect> {
    check(destination).await?;

    Ok(Redirect::back())
}

pub async fn check(mut destination: S3Destination) -> laravel::Result<bool> {
    let result = match destination.client() {
        Ok(bucket) => bucket.check().await,
        Err(error) => Err(error),
    };

    match result {
        Ok(()) => {
            update!(destination {
                status: "ok",
                status_detail: None::<String>,
                checked_at: laravel::now(),
            })
            .await?;
            inertia::flash("toast", format!("{} accepts backups.", destination.name))?;
        }
        Err(error) => {
            update!(destination {
                status: "failed",
                status_detail: Some(error.to_string()),
                checked_at: laravel::now(),
            })
            .await?;
            inertia::flash("error", format!("{}: {error}", destination.name))?;
        }
    }

    Ok(destination.status == "ok")
}
