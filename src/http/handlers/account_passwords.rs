use laravel::auth::Auth;
use laravel::hash::Password;
use laravel::inertia;
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::validation::invalid;

use crate::models::User;
use crate::support::account_sessions;

#[laravel::input]
#[validate(authenticated)]
pub struct ChangePassword {
    #[validate(required)]
    current_password: Password,
    #[validate(required, password, confirmed)]
    password: Password,
}

/// Changes the account's password and signs it out everywhere else.
pub async fn update(
    auth: Auth<User>,
    session: Session,
    Valid(form): Valid<ChangePassword>,
) -> laravel::Result<Redirect> {
    let user = auth.user().await?.or_abort(401)?;
    // The same allowance as unlocking: both guess the same password.
    let limit = Limit::per_minute(5);
    let key = format!("unlock:{}", user.id);
    if rate_limit::check(&key, limit).await?.is_err() {
        invalid!(current_password => "Too many tries. Wait a minute and try again.");
    }
    if !auth.check_password(&form.current_password).await? {
        rate_limit::hit(&key, limit).await?;
        invalid!(current_password => "That isn't your current password.");
    }
    rate_limit::clear(&key).await?;

    let here = account_sessions::public_id(&session.id());
    account_sessions::end(&user, |other| other != here).await?;
    auth.update_password(&form.password).await?;
    tracing::info!(user = user.id, "changed the account password");
    inertia::flash("toast", "Password changed. You are signed out everywhere else.")?;

    Ok(Redirect::back())
}
