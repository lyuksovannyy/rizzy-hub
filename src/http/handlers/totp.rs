use laravel::auth::Authenticated;
use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::http::handlers::settings;
use crate::http::handlers::unlocks::totp_for;
use crate::models::User;

#[laravel::input]
#[validate(authenticated)]
pub struct ConfirmTotp {
    #[validate(required, digits(6))]
    code: String,
}

/// Turns on authenticator-app codes once the person proves their app has the secret.
pub async fn store(
    Authenticated(mut user): Authenticated<User>,
    session: Session,
    Valid(form): Valid<ConfirmTotp>,
) -> laravel::Result<Redirect> {
    let Some(secret) = settings::pending_totp(&session) else {
        invalid!(code => "Reload the page and scan the new code.");
    };

    let matches = totp_for(&secret, &user.email).is_some_and(|totp| totp.check_current(&form.code).is_some());
    if !matches {
        invalid!(code => "That code didn't match. Check your phone's clock and try again.");
    }

    update!(user { totp_secret: &secret }).await?;
    settings::clear_pending_totp(&session);
    inertia::flash("toast", "Authenticator codes are on.")?;

    Ok(Redirect::back())
}

pub async fn destroy(Authenticated(mut user): Authenticated<User>) -> laravel::Result<Redirect> {
    update!(user {
        totp_secret: None::<String>
    })
    .await?;
    inertia::flash("toast", "Authenticator codes are off.")?;

    Ok(Redirect::back())
}
