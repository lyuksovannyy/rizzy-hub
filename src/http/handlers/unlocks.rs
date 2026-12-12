use laravel::auth::Authenticated;
use laravel::config::Section;
use laravel::hash::{self, Password};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::validation::{ValidRequest, invalid};
use totp_rs::{Secret, Totp};

use crate::config::hub::Hub;
use crate::models::{Passkey, User};
use crate::support::unlock;

#[laravel::input]
#[validate(authenticated)]
pub struct Unlock {
    password: Option<Password>,
    code: Option<String>,
}

pub async fn create(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    let has_passkeys = Passkey::query().filter(Passkey::user_id.eq(user.id)).exists().await?;

    Ok(inertia::render(
        "auth/Unlock",
        props! {
            hasPasskeys => has_passkeys,
            hasTotp => user.has_totp(),
        },
    ))
}

/// Unlocks with the account password or a code from the authenticator app.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    hub: Section<Hub>,
    session: Session,
    form: ValidRequest<Unlock>,
) -> laravel::Result<Redirect> {
    let limit = Limit::per_minute(5);
    let key = format!("unlock:{}", user.id);

    rate_limit::check(&key, limit).await??;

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

    Ok(Redirect::to(unlock::take_intended(&session)).with_cookie(cookie))
}

/// The Lock button.
pub async fn destroy(session: Session) -> Redirect {
    unlock::revoke(&session);

    Redirect::to("/").without_cookie(unlock::COOKIE)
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
