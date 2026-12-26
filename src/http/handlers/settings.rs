use laravel::auth::Authenticated;
use laravel::inertia::{self, Page, props};
use laravel::model::update;
use laravel::prelude::*;
use serde_json::json;
use totp_rs::Secret;

use crate::http::handlers::unlocks::totp_for;
use crate::models::{Passkey, User};
use crate::support::account_sessions;

const PENDING_TOTP: &str = "totp.pending";

#[laravel::input]
#[validate(authenticated)]
pub struct Preferences {
    // Not `contains`, which looks for an item in a list.
    #[validate(max_length(500), regex(r"\{query\}").message("Put {query} where the words go, like https://duckduckgo.com/?q={query}."))]
    pub search_url: Option<String>,
}

pub async fn show(Authenticated(user): Authenticated<User>, session: Session) -> laravel::Result<Page> {
    let sessions = account_sessions::open(&user, &session).await?;
    let passkeys = Passkey::query()
        .filter(Passkey::user_id.eq(user.id))
        .order_by(Passkey::id.asc())
        .get()
        .await?;

    let pending = if user.has_totp() {
        None
    } else {
        let secret = session
            .get::<String>(PENDING_TOTP)
            .unwrap_or_else(|| Secret::generate().to_base32());
        session.put(PENDING_TOTP, &secret);
        totp_for(&secret, &user.email).map(|totp| {
            json!({
                "secret": secret,
                "url": totp.to_url().unwrap_or_default(),
                "qr": totp.to_qr_base64().unwrap_or_default(),
            })
        })
    };

    Ok(inertia::render(
        "Settings",
        props! {
            uuid => user.uuid,
            sessions,
            passkeys,
            hasTotp => user.has_totp(),
            pendingTotp => pending,
            searchUrl => user.search_template().to_owned(),
        },
    ))
}

pub async fn update(
    Authenticated(mut user): Authenticated<User>,
    Valid(form): Valid<Preferences>,
) -> laravel::Result<Redirect> {
    update!(user {
        search_url: form.search_url
    })
    .await?;
    inertia::flash("toast", "Saved.")?;

    Ok(Redirect::back())
}

pub fn pending_totp(session: &Session) -> Option<String> {
    session.get(PENDING_TOTP)
}

pub fn clear_pending_totp(session: &Session) {
    session.forget(PENDING_TOTP);
}
