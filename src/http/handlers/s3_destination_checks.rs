use laravel::inertia;
use laravel::prelude::*;

use crate::models::S3Destination;
use crate::support::s3_checks;

/// Writes and deletes a small object to prove the endpoint, bucket and keys work.
pub async fn store(destination: S3Destination) -> laravel::Result<Redirect> {
    check(destination).await?;

    Ok(Redirect::back())
}

/// Checks it and tells whoever asked.
pub async fn check(destination: S3Destination) -> laravel::Result<()> {
    let name = &destination.name;
    match s3_checks::check(&destination).await? {
        Some(Ok(())) => inertia::flash("toast", format!("{name} accepts backups."))?,
        Some(Err(refusal)) => inertia::flash("error", format!("{name}: {}", refusal.why))?,
        None => inertia::flash("error", format!("{name} was changed meanwhile. Test it again."))?,
    }

    Ok(())
}
