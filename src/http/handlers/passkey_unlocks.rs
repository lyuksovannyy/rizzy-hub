use laravel::auth::Authenticated;
use laravel::config::Section;
use laravel::model::update;
use laravel::prelude::*;
use serde_json::{Value, json};
use webauthn_rs::prelude::{PasskeyAuthentication, PublicKeyCredential};

use crate::config::hub::Hub;
use crate::models::{Passkey, User};
use crate::support::{passkeys, unlock};

const STATE: &str = "passkey.authentication";

/// Starts a passkey unlock and returns the browser's request options.
pub async fn create(Authenticated(user): Authenticated<User>, session: Session) -> laravel::Result<Json<Value>> {
    let credentials: Vec<_> = Passkey::query()
        .filter(Passkey::user_id.eq(user.id))
        .get()
        .await?
        .iter()
        .filter_map(Passkey::webauthn_passkey)
        .collect();

    if credentials.is_empty() {
        laravel::abort!(404);
    }

    let (options, state) = passkeys::webauthn()?
        .start_passkey_authentication(&credentials)
        .map_err(|error| laravel::Error::msg(error.to_string()))?;

    session.put(STATE, &state);

    Ok(Json(json!(options)))
}

/// Finishes the passkey unlock. Answers JSON because the browser's WebAuthn call drives it.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    hub: Section<Hub>,
    session: Session,
    request: Request,
) -> laravel::Result<Response> {
    let credential: PublicKeyCredential = json_body(&request)?;
    let Some(state) = session.pull::<PasskeyAuthentication>(STATE) else {
        laravel::abort!(422);
    };

    let result = match passkeys::webauthn()?.finish_passkey_authentication(&credential, &state) {
        Ok(result) => result,
        Err(error) => {
            return Ok(Json(json!({ "ok": false, "message": error.to_string() })).into_response());
        }
    };

    for mut passkey in Passkey::query().filter(Passkey::user_id.eq(user.id)).get().await? {
        let Some(mut stored) = passkey.webauthn_passkey() else {
            continue;
        };
        if stored.update_credential(&result).is_some() {
            update!(passkey {
                credential: serde_json::to_string(&stored)?,
                last_used_at: laravel::now(),
            })
            .await?;
        }
    }

    let cookie = unlock::grant(&session, &hub);
    let redirect = unlock::take_intended(&session);

    Ok(Json(json!({ "ok": true, "redirect": redirect }))
        .with_cookie(cookie)
        .into_response())
}

/// WebAuthn payloads are foreign types, so they are decoded with serde rather than Laravel's input layer...
pub fn json_body<T: serde::de::DeserializeOwned>(request: &Request) -> laravel::Result<T> {
    let body = request.content().or_abort(400)?;

    serde_json::from_slice(body).map_err(|_| laravel::abort(422))
}
