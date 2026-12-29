use laravel::inertia;
use laravel::prelude::*;

use crate::models::Deployment;
use crate::support::deploys::{self, Cancellation};

/// Stops a deploy: now if it hasn't started, else before its next command, if there is one.
pub async fn store(mut deployment: Deployment) -> laravel::Result<Redirect> {
    if deployment.action != "deploy" {
        inertia::flash("error", "Only a deploy can be cancelled.")?;
        return Ok(Redirect::back());
    }

    match deploys::cancel(&mut deployment).await? {
        Cancellation::Ended => inertia::flash("toast", "Cancelled before it started.")?,
        Cancellation::Asked => inertia::flash(
            "toast",
            "Cancelling. A command that runs now is finished first. If it was the last one, the deploy ends as usual.",
        )?,
        Cancellation::AskedOfWaiting => inertia::flash(
            "toast",
            "Cancelling. The hub undoes the deploy as soon as it can go on with its machine.",
        )?,
        Cancellation::Finishing => inertia::flash(
            "error",
            "Too late to cancel: the new containers are in service, and the hub only finishes the deploy.",
        )?,
        Cancellation::TooLate => inertia::flash("error", "Too late to cancel: the deploy has already ended.")?,
    }

    Ok(Redirect::back())
}
