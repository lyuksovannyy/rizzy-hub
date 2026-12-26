use laravel::inertia::{self, Props, props};
use laravel::prelude::*;
use serde_json::json;

use crate::config::hub::Hub;
use crate::models::{Appearance, Passkey, User};
use crate::support::{catalog, unlock};

pub struct HandleInertiaRequests;

impl inertia::Middleware for HandleInertiaRequests {
    async fn share(&self, request: &Request) -> laravel::Result<Props> {
        let user: Option<User> = request.user().await?;
        let session = request.session().ok();
        let config = laravel::config();
        let hub = config.section::<Hub>();

        let cookie = request.cookie(unlock::COOKIE);
        let unlocked_until = session.and_then(|session| unlock::active_until(session, cookie.as_deref(), hub));

        let appearance = Appearance::current().await?;
        let unlock_methods = match (&user, unlocked_until) {
            (Some(user), None) => Some(unlock_methods(user).await?),
            _ => None,
        };

        // Read once the page renders: the unlock gate, which runs after this, pushes the deadline.
        // Partial reloads push it too, so they always bring the new one.
        let deadline = {
            let (session, hub) = (session.cloned(), hub.clone());
            inertia::always(inertia::lazy(async move || {
                session.and_then(|session| unlock::active_until(&session, cookie.as_deref(), &hub))
            }))
        };

        Ok(props! {
            // Not `name`: a page's own prop of that name would take its place.
            appName => config.app.name.clone(),
            appearance => Appearance::shared(appearance.as_ref()),
            unlockMethods => unlock_methods,
            unlockPrompt => session.and_then(|session| session.get::<String>(unlock::PROMPT)),
            auth => user.map(|user| json!({ "id": user.id, "name": user.name, "email": user.email })),
            unlockedUntil => deadline,
            // The server's clock, so the page can tell when `unlockedUntil` passes.
            now => laravel::now().timestamp().as_second(),
            hubTimezone => hub.timezone().iana_name().map(str::to_owned),
            apps => catalog::APPS.iter().map(|app| json!({ "key": app.key, "name": app.name })).collect::<Vec<_>>(),
            status => session.and_then(|session| session.get::<String>("status")),
        })
    }

    fn configure(&self, config: inertia::Config) -> inertia::Config {
        config.encrypt_history(secure_context(&laravel::config().app.url))
    }

    fn error_page(&self) -> Option<&str> {
        Some("Error")
    }
}

/// What the unlock dialog offers. Only asked while locked, so unlocked pages skip the query.
async fn unlock_methods(user: &User) -> laravel::Result<serde_json::Value> {
    let passkeys = Passkey::query().filter(Passkey::user_id.eq(user.id)).exists().await?;

    Ok(json!({ "passkeys": passkeys, "totp": user.has_totp() }))
}

/// Whether browsers treat APP_URL as a secure context. History encryption needs Web Crypto,
/// which exists only there, and without it every Inertia visit fails, so a hub served over
/// plain http on a LAN address keeps its history unencrypted instead.
fn secure_context(app_url: &str) -> bool {
    let Ok(url) = url::Url::parse(app_url) else {
        return false;
    };

    url.scheme() == "https"
        || match url.host() {
            Some(url::Host::Domain(host)) => host == "localhost" || host.ends_with(".localhost"),
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            None => false,
        }
}

#[cfg(test)]
mod tests {
    use super::secure_context;

    #[test]
    fn history_is_encrypted_only_where_browsers_offer_web_crypto() {
        assert!(secure_context("https://hub.example.com"));
        assert!(secure_context("http://localhost:8000"));
        assert!(secure_context("http://127.0.0.1:8000"));
        assert!(secure_context("http://[::1]:8000"));
        assert!(!secure_context("http://192.168.0.113:8000"));
        assert!(!secure_context("http://hub.lan"));
    }
}
