//! The hub's own settings, accounts and appearance.

use laravel::http::middleware::LimitUploads;
use laravel::prelude::*;

use crate::http::handlers::{
    account_passwords, account_sessions, accounts, appearances, home_widgets, maintenance, maintenance_cleanups,
    maintenance_image_checks, notification_channel_tests, notification_channels, notification_reads, notifications,
    passkeys, settings, sso_enforcements, sso_identities, sso_provider_checks, sso_providers, totp,
};

pub fn routes(route: &mut Router) {
    // Customizing the startpage, its privacy options included, needs full access.
    route.put("/home/widgets", home_widgets::update);
    route.get("/appearance", appearances::edit);
    route
        .put("/appearance", appearances::update)
        .middleware(LimitUploads::megabytes(60));
    route.get("/settings", settings::show);
    route.put("/settings", settings::update);
    route.get("/settings/maintenance", maintenance::show);
    route.put("/settings/maintenance", maintenance::update);
    route.post("/settings/maintenance/cleanups", maintenance_cleanups::store);
    route.post("/settings/maintenance/image-checks", maintenance_image_checks::store);
    route.get("/settings/sign-in", sso_providers::index);
    route.post("/settings/sso-enforcement", sso_enforcements::store);
    route.delete("/settings/sso-enforcement", sso_enforcements::destroy);
    route.post("/settings/sso-providers", sso_providers::store);
    route.put("/settings/sso-providers/{sso_provider}", sso_providers::update);
    route.delete("/settings/sso-providers/{sso_provider}", sso_providers::destroy);
    route.post(
        "/settings/sso-providers/{sso_provider}/checks",
        sso_provider_checks::store,
    );
    route.post(
        "/settings/sso-providers/{sso_provider}/identities",
        sso_identities::store,
    );
    route.delete("/settings/sso-identities/{sso_identity}", sso_identities::destroy);
    route.get("/settings/notifications", notification_channels::index);
    route.post("/settings/notification-channels", notification_channels::store);
    route.put(
        "/settings/notification-channels/{notification_channel}",
        notification_channels::update,
    );
    route.delete(
        "/settings/notification-channels/{notification_channel}",
        notification_channels::destroy,
    );
    route.post(
        "/settings/notification-channels/{notification_channel}/tests",
        notification_channel_tests::store,
    );
    // Names of servers and services are in them, and those are private while locked.
    route.get("/notifications", notifications::index);
    route.get("/notifications/recent", notifications::recent);
    route.post("/notifications/reads", notification_reads::store);
    route.put("/settings/password", account_passwords::update);
    route.delete("/settings/sessions", account_sessions::destroy_all);
    route.delete("/settings/sessions/{session}", account_sessions::destroy);
    route.get("/settings/accounts", accounts::index);
    route.post("/settings/accounts", accounts::store);
    route.delete("/settings/accounts/{user}", accounts::destroy);
    route.post("/settings/totp", totp::store);
    route.delete("/settings/totp", totp::destroy);
    route.post("/passkeys/options", passkeys::create);
    route.post("/passkeys", passkeys::store);
    route.delete("/passkeys/{passkey}", passkeys::destroy);
}
