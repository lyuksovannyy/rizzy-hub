//! The hub's own settings, accounts and appearance.

use laravel::http::middleware::LimitUploads;
use laravel::prelude::*;

use crate::http::handlers::{accounts, appearances, home_widgets, passkeys, settings, totp};

pub fn routes(route: &mut Router) {
    // Customizing the startpage, its privacy options included, needs full access.
    route.put("/home/widgets", home_widgets::update);
    route.get("/appearance", appearances::edit);
    route
        .put("/appearance", appearances::update)
        .middleware(LimitUploads::megabytes(60));
    route.get("/settings", settings::show);
    route.put("/settings", settings::update);
    route.post("/accounts", accounts::store);
    route.post("/settings/totp", totp::store);
    route.delete("/settings/totp", totp::destroy);
    route.post("/passkeys/options", passkeys::create);
    route.post("/passkeys", passkeys::store);
    route.delete("/passkeys/{passkey}", passkeys::destroy);
}
