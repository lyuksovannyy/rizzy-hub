use laravel::auth::Authenticated;
use laravel::config::Section;
use laravel::hash::{self, Password};
use laravel::inertia;
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::validation::{ValidRequest, invalid};
use totp_rs::{Secret, Totp};

use crate::config::hub::Hub;
use crate::models::User;
use crate::support::unlock;

#[laravel::input]
#[validate(authenticated)]
pub struct Unlock {
    password: Option<Password>,
    code: Option<String>,
    /// The page asked for. Only one of the hub's own paths is followed.
    to: Option<String>,
    /// Load `to` as a whole new page, for the locked page that stood in for it.
    reload: Option<bool>,
}

/// Unlocks with the account password or a code from the authenticator app, from the unlock
/// dialog, then goes to the page that was asked for.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    hub: Section<Hub>,
    session: Session,
    form: ValidRequest<Unlock>,
) -> laravel::Result<Response> {
    let limit = Limit::per_minute(5);
    let key = format!("unlock:{}", user.id);

    if rate_limit::check(&key, limit).await?.is_err() {
        if form.password.is_some() {
            invalid!(password => "Too many tries. Wait a minute and try again.");
        }
        invalid!(code => "Too many tries. Wait a minute and try again.");
    }

    let accepted = match (&form.password, &form.code) {
        (Some(password), _) => hash::check(password, &user.password).await,
        (None, Some(code)) => totp_matches(&user, code),
        (None, None) => invalid!(password => "Enter your password or a code."),
    };

    if !accepted {
        rate_limit::hit(&key, limit).await?;
        if form.password.is_some() {
            invalid!(password => "That password didn't match.");
        }
        invalid!(code => "That code didn't match.");
    }

    rate_limit::clear(&key).await?;
    let cookie = unlock::grant(&session, &hub);
    let to = unlock::destination(form.to.as_deref());

    if form.reload == Some(true) {
        return Ok(inertia::location(to)?.with_cookie(cookie));
    }

    Ok(Redirect::to(to).status(303).with_cookie(cookie).into_response())
}

/// The Lock button.
pub async fn destroy(session: Session) -> laravel::Result<Redirect> {
    unlock::revoke(&session);
    inertia::clear_history()?;

    Ok(Redirect::to("/").without_cookie(unlock::COOKIE))
}

pub fn totp_for(secret: &str, account: &str) -> Option<Totp> {
    let secret = Secret::try_from_base32(secret).ok()?;

    totp_rs::Builder::new()
        .with_secret(secret)
        .with_issuer(Some("Rizzy Hub".to_owned()))
        .with_account_name(account.to_owned())
        .build()
        .ok()
}

fn totp_matches(user: &User, code: &str) -> bool {
    user.totp_secret
        .as_deref()
        .and_then(|secret| totp_for(secret, &user.email))
        .is_some_and(|totp| totp.check_current(code.trim()).is_some())
}
