use laravel::auth::Authenticated;
use laravel::inertia;
use laravel::model::create;
use laravel::prelude::*;
use serde::Deserialize;
use serde_json::{Value, json};
use webauthn_rs::prelude::{PasskeyRegistration, RegisterPublicKeyCredential};

use crate::http::handlers::passkey_unlocks;
use crate::models::{Passkey, User};
use crate::support::passkeys;

const STATE: &str = "passkey.registration";

#[derive(Deserialize)]
pub struct NewPasskey {
    name: String,
    credential: RegisterPublicKeyCredential,
}

/// Starts registering a passkey and returns the browser's creation options.
pub async fn create(Authenticated(user): Authenticated<User>, session: Session) -> laravel::Result<Json<Value>> {
    let existing: Vec<_> = Passkey::query()
        .filter(Passkey::user_id.eq(user.id))
        .get()
        .await?
        .iter()
        .filter_map(Passkey::webauthn_passkey)
        .map(|passkey| passkey.cred_id().clone())
        .collect();

    let (options, state) = passkeys::webauthn()?
        .start_passkey_registration(passkeys::user_handle(user.id), &user.email, &user.name, Some(existing))
        .map_err(|error| laravel::Error::msg(error.to_string()))?;

    session.put(STATE, &state);

    Ok(Json(json!(options)))
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    session: Session,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let form: NewPasskey = passkey_unlocks::json_body(&request)?;
    let Some(state) = session.pull::<PasskeyRegistration>(STATE) else {
        laravel::abort!(422);
    };

    let passkey = match passkeys::webauthn()?.finish_passkey_registration(&form.credential, &state) {
        Ok(passkey) => passkey,
        Err(error) => return Ok(Json(json!({ "ok": false, "message": error.to_string() }))),
    };

    let name = form.name.trim();
    create!(Passkey {
        user: &user,
        name: if name.is_empty() { "Passkey" } else { name },
        credential: serde_json::to_string(&passkey)?,
    })
    .await?;
    inertia::flash("toast", "Passkey added.")?;

    Ok(Json(json!({ "ok": true })))
}

pub async fn destroy(Authenticated(user): Authenticated<User>, passkey: Passkey) -> laravel::Result<Redirect> {
    if passkey.user_id != user.id {
        laravel::abort!(404);
    }

    passkey.delete().await?;

    Ok(Redirect::back())
}
