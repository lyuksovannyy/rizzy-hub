use laravel::auth::{Authenticate, RedirectIfAuthenticated};
use laravel::http::MiddlewareGroup;
use laravel::prelude::*;

use crate::http::handlers::{
    appearance_files, appearance_themes, bookmark_groups, bookmarks, certificate_authorities, container_icons,
    first_run, home, home_notes, panels, passkey_unlocks, search_engine_icons, sessions, sso_logins, unlocks,
};
use crate::http::middleware::{require_unlock, require_visible};

mod ai;
mod apps;
mod backups;
mod containers;
mod git;
mod network;
mod projects;
mod servers;
mod settings;
mod sso;

/// The three tiers every route belongs to. `tests/route_tiers.rs` walks them.
pub fn routes(route: &mut Router) {
    // The panel's own background and favicon, shown on the sign-in page too.
    route.get("/appearance/{file}", appearance_files::show);

    // Where sign-in providers send people back: guests logging in and accounts linking themselves.
    // It counts only for a trip this session started, and checks the unlock itself before linking.
    // No throttle by address here or on the redirect: behind the hub's proxy all guests share one,
    // so a single visitor could shut everyone out.
    route.get("/auth/sso/callback", sso_logins::store);

    route.middleware(RedirectIfAuthenticated).group(guest);
    route.middleware(Authenticate).group(signed_in);
    route.middleware(unlocked()).group(full_access);

    route.fallback(async || laravel::abort(404));
}

pub fn unlocked() -> MiddlewareGroup {
    MiddlewareGroup::new().with(Authenticate).with(require_unlock)
}

fn guest(route: &mut Router) {
    route.get("/setup", first_run::create);
    route.post("/setup", first_run::store);
    route.get("/login", sessions::create);
    route.post("/login", sessions::store);
    route.get("/auth/sso/{sso_provider}/redirect", sso_logins::create);
}

/// Logged in, not unlocked: the startpage and personal, low-stakes data.
fn signed_in(route: &mut Router) {
    route.get("/", home::show);
    route.get("/search-engines/{engine}/icon", search_engine_icons::show);
    route.get("/container-icons/{service}/{name}", container_icons::show);

    // Personal data on the startpage: hidden while locked, it can't be changed while locked either.
    route
        .put("/home/note", home_notes::update)
        .middleware(require_visible(&["notes"]));
    route
        .post("/bookmarks", bookmarks::store)
        .middleware(require_visible(&["bookmarks"]));
    route
        .put("/bookmarks/{bookmark}", bookmarks::update)
        .middleware(require_visible(&["bookmarks"]));
    route
        .delete("/bookmarks/{bookmark}", bookmarks::destroy)
        .middleware(require_visible(&["bookmarks"]));
    route
        .put("/bookmark-groups", bookmark_groups::update)
        .middleware(require_visible(&["bookmarks"]));
    route
        .delete("/bookmark-groups", bookmark_groups::destroy)
        .middleware(require_visible(&["bookmarks"]));
    route
        .post("/panels", panels::store)
        .middleware(require_visible(&["panels"]));
    route
        .delete("/panels/{panel}", panels::destroy)
        .middleware(require_visible(&["panels"]));

    route.post("/unlock", unlocks::store);
    route.delete("/unlock", unlocks::destroy);
    route.post("/unlock/passkey/options", passkey_unlocks::create);
    route.post("/unlock/passkey", passkey_unlocks::store);

    route.get("/certificate-authority", certificate_authorities::show);

    route.put("/appearance/theme", appearance_themes::update);

    route.post("/logout", sessions::destroy);
}

/// Unlocked: anything that can touch a server, an AI agent, or another account. One file per area.
fn full_access(route: &mut Router) {
    ai::routes(route);
    apps::routes(route);
    backups::routes(route);
    containers::routes(route);
    git::routes(route);
    network::routes(route);
    projects::routes(route);
    servers::routes(route);
    settings::routes(route);
    sso::routes(route);
}
