use laravel::auth::Authenticated;
use laravel::model::update;
use laravel::prelude::*;
use laravel::str::Uuid;

use crate::models::{Notification, User};

#[laravel::input]
#[validate(authenticated)]
pub struct Read {
    /// The newest one that was on the screen: one that came in since stays unread.
    pub through: Uuid,
}

/// Marks a notification and all older ones as read by this account.
pub async fn store(
    Authenticated(mut user): Authenticated<User>,
    Valid(read): Valid<Read>,
) -> laravel::Result<StatusCode> {
    let newest = Notification::query()
        .filter(Notification::uuid.eq(read.through))
        .first()
        .await?
        .or_abort(404)?;
    if user.notifications_read.is_none_or(|read| read < newest.id) {
        update!(user {
            notifications_read: Some(newest.id),
        })
        .await?;
    }

    Ok(StatusCode::NO_CONTENT)
}
