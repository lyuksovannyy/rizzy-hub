use laravel::console::{Console, command};

use crate::models::SsoProvider;

/// Let passwords log in to the hub again, when the sign-in provider is down or set up wrong.
#[command("hub:sso-off")]
pub async fn sso_off(console: &mut Console) -> laravel::Result<()> {
    if SsoProvider::stop_requiring().await? {
        tracing::warn!("password logins turned back on from the console");
        console.success("Password logins are on again. Log in with your email and password.");
    } else {
        console.info("Password logins were already on. Nothing changed.");
    }

    Ok(())
}
