use laravel::inertia;
use laravel::prelude::*;

use crate::models::NotificationChannel;
use crate::support::notifications;

/// Sends a message through the channel now, also when it is off.
pub async fn store(mut channel: NotificationChannel) -> laravel::Result<Redirect> {
    match notifications::test(&mut channel).await {
        Ok(()) => inertia::flash("toast", format!("{} took the test message.", channel.name))?,
        Err(error) => inertia::flash("error", format!("{} did not take it. {error}", channel.name))?,
    }

    Ok(Redirect::back())
}
