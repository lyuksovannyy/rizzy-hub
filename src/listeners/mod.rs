use laravel::event::{Event, listener};

use crate::events::OperationFinished;
use crate::support::notifications;

/// Runs in the background, after the operation's row is final: nothing here can fail or hold up
/// the operation itself.
#[listener]
pub async fn notify_about_operation(event: Event<OperationFinished>) -> laravel::Result<()> {
    if let Some(message) = notifications::about_operation(&event) {
        notifications::send(message).await?;
    }

    Ok(())
}
