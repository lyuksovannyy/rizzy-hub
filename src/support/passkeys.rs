use url::Url;
use webauthn_rs::prelude::{Uuid, Webauthn, WebauthnBuilder};

/// Passkeys are bound to APP_URL's host, so APP_URL must be the address the browser uses...
pub fn webauthn() -> laravel::Result<Webauthn> {
    let config = laravel::config();
    let origin = Url::parse(&config.app.url).map_err(|error| laravel::Error::msg(error.to_string()))?;
    let rp_id = origin.host_str().unwrap_or("localhost").to_owned();

    WebauthnBuilder::new(&rp_id, &origin)
        .and_then(|builder| builder.rp_name(&config.app.name).build())
        .map_err(|error| laravel::Error::msg(format!("passkeys are unavailable: {error}")))
}

pub fn user_handle(user_id: u64) -> Uuid {
    Uuid::from_u64_pair(0x7269_7a7a_7968_7562, user_id)
}
