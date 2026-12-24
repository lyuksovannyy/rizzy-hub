//! Turning password logins off, for every account. Unlocking never changes: it still takes the
//! password, a code or a passkey.

use laravel::auth::{Authenticated, RememberToken};
use laravel::config::app::Environment;
use laravel::db;
use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;
use laravel::str::Uuid;
use serde::{Deserialize, Serialize};

use crate::http::handlers::sso_identities;
use crate::models::{SsoIdentity, SsoProvider, User};

const PROOF: &str = "sso.proof";

/// Left in a session that a provider opened: the link it used, and how the provider was set up.
#[derive(Serialize, Deserialize)]
struct Proof {
    identity: Uuid,
    registration: String,
}

pub fn prove(session: &Session, identity: &SsoIdentity, provider: &SsoProvider) {
    session.put(
        PROOF,
        Proof {
            identity: identity.uuid,
            registration: provider.registration(),
        },
    );
}

/// The provider this very session signed in with, if the link still stands and nothing about the
/// provider changed since. Only that shows the way in works before the other one closes.
pub async fn proven(session: &Session, user: &User) -> laravel::Result<Option<SsoProvider>> {
    let Some(proof) = session.get::<Proof>(PROOF) else {
        return Ok(None);
    };
    let identity = SsoIdentity::query()
        .filter(SsoIdentity::uuid.eq(proof.identity))
        .filter(SsoIdentity::user_id.eq(user.id))
        .first()
        .await?;
    let Some(identity) = identity else {
        return Ok(None);
    };
    let provider = SsoProvider::find(identity.sso_provider_id).await?;

    Ok(provider.filter(|provider| provider.enabled && provider.registration() == proof.registration))
}

/// What to run on the hub's machine when the provider is down and nobody can sign in.
pub fn way_out() -> &'static str {
    if laravel::config().app.env == Environment::Production {
        "podman exec rizzy-hub rizzy-hub hub:sso-off"
    } else {
        "cargo run -- hub:sso-off"
    }
}

pub async fn store(Authenticated(user): Authenticated<User>, session: Session) -> laravel::Result<Redirect> {
    let required = db::transaction(async |_| {
        SsoProvider::take_turn().await?;
        let Some(mut provider) = proven(&session, &user).await? else {
            return Ok(None);
        };

        SsoProvider::stop_requiring().await?;
        update!(provider {
            required_since: laravel::now().timestamp(),
        })
        .await?;
        // "Remember me" cookies come from password logins and would keep opening the hub for 400 days.
        update!(User::query() {
            remember_token: None::<RememberToken>
        })
        .await?;

        Ok(Some(provider))
    })
    .await?;
    let Some(provider) = required else {
        inertia::flash(
            "error",
            "Nothing shows yet that you can get in without a password. Log out, sign in with a provider, unlock, and turn this on from that session.",
        )?;
        return Ok(Redirect::to(sso_identities::PAGE));
    };
    tracing::warn!(provider = %provider.name, user = user.id, "password logins turned off");
    inertia::flash(
        "toast",
        format!("Password logins are off. {} is the way in now.", provider.name),
    )?;

    Ok(Redirect::to(sso_identities::PAGE))
}

pub async fn destroy(Authenticated(user): Authenticated<User>) -> laravel::Result<Redirect> {
    SsoProvider::stop_requiring().await?;
    tracing::warn!(user = user.id, "password logins turned back on");
    inertia::flash("toast", "Passwords log in again.")?;

    Ok(Redirect::to(sso_identities::PAGE))
}
