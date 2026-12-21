use laravel::auth::{Authenticate, RedirectIfAuthenticated};
use laravel::http::MiddlewareGroup;
use laravel::http::middleware::LimitUploads;
use laravel::prelude::*;

use crate::http::handlers::{
    accounts, agent_harnesses, agent_instances, agent_mains, agent_pairings, agent_setups, agent_sign_ins, agents,
    app_installs, appearance_files, appearance_themes, appearances, apps, backup_restores, bookmark_groups, bookmarks,
    certificate_authorities, container_actions, container_logs, containers, database_backup_schedules,
    database_backups, database_deployments, database_dumps, database_restores, databases, dns_providers, dns_records,
    domains, first_run, git_providers, git_repositories, home, home_notes, home_widgets, hub_backups, local_dns,
    local_servers, network_syncs, panels, passkey_unlocks, passkeys, projects, proxies, proxy_routes, proxy_syncs,
    recovery_keys, recovery_sheets, s3_destination_checks, s3_destination_priorities, s3_destinations, s3_installs,
    search_engine_icons, server_checks, server_gateways, server_restores, server_setups, server_wireguards, servers,
    service_backup_schedules, service_backups, service_database_drafts, service_databases, service_deployments,
    service_domain_guards, service_domains, service_git_sources, service_sign_ins, service_stops, services, sessions,
    settings, sso, sso_admins, totp, unlocks, zones,
};
use crate::http::handlers::{server_terminals, terminal_sockets};
use crate::http::middleware::{require_unlock, require_visible};

/// The three tiers every route belongs to. `tests/route_tiers.rs` walks them.
pub fn routes(route: &mut Router) {
    // The panel's own background and favicon, shown on the sign-in page too.
    route.get("/appearance/{file}", appearance_files::show);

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
}

/// Logged in, not unlocked: the startpage and personal, low-stakes data.
fn signed_in(route: &mut Router) {
    route.get("/", home::show);
    route.get("/search-engines/{engine}/icon", search_engine_icons::show);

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

/// Unlocked: anything that can touch a server, an AI agent, or another account.
fn full_access(route: &mut Router) {
    // Customizing the startpage, its privacy options included, needs full access.
    route.put("/home/widgets", home_widgets::update);
    route.get("/appearance", appearances::edit);
    route
        .put("/appearance", appearances::update)
        .middleware(LimitUploads::megabytes(60));
    route.get("/containers", containers::index);
    route.get("/containers/{server}/{name}/logs", container_logs::show);
    route.post("/containers/{server}/{name}/actions", container_actions::store);

    route.get("/sso", sso::show);
    route.post("/sso", sso::store);
    route.post("/sso/{service}/admin", sso_admins::store);
    route.get("/apps/{app}", apps::show);
    route.post("/apps/{app}/installs", app_installs::store);

    route.get("/projects", projects::index);
    route.post("/projects", projects::store);
    route.get("/projects/{project}", projects::show);
    route.put("/projects/{project}", projects::update);
    route.delete("/projects/{project}", projects::destroy);
    route.post("/projects/{project}/services", services::store);
    route.get("/services/{service}", services::show);
    route.put("/services/{service}", services::update);
    route.delete("/services/{service}", services::destroy);
    route.post("/services/{service}/deployments", service_deployments::store);
    route.put("/services/{service}/git-source", service_git_sources::update);
    route.delete("/services/{service}/git-source", service_git_sources::destroy);
    route.post("/services/{service}/stops", service_stops::store);
    route.post("/services/{service}/backups", service_backups::store);
    route.put("/services/{service}/backup-schedule", service_backup_schedules::update);
    route.post("/backups/{backup}/restores", backup_restores::store);
    route.post("/services/{service}/domains", service_domains::store);
    route.delete("/service-domains/{service_domain}", service_domains::destroy);
    route.put("/service-domains/{service_domain}/guard", service_domain_guards::update);
    route.post("/services/{service}/sign-in", service_sign_ins::store);
    route.delete("/services/{service}/sign-in", service_sign_ins::destroy);
    route.post("/services/{service}/databases", service_databases::store);
    route.post("/services/{service}/database-drafts", service_database_drafts::store);
    route.get("/databases/{database}", databases::show);
    route.delete("/databases/{database}", databases::destroy);
    route.post("/databases/{database}/deployments", database_deployments::store);
    route.get("/databases/{database}/dump", database_dumps::show);
    route.post("/databases/{database}/backups", database_backups::store);
    route.put(
        "/databases/{database}/backup-schedule",
        database_backup_schedules::update,
    );
    route.post("/database-backups/{database_backup}/restores", database_restores::store);

    route.get("/backups", hub_backups::index);
    route.post("/backups", hub_backups::store);
    route.post("/backups/recovery-key", recovery_keys::store);
    route.get("/backups/restore-sheet", recovery_sheets::show);

    route.get("/servers", servers::index);
    route.post("/servers", servers::store);
    route.post("/servers/local", local_servers::store);
    route.get("/servers/{server}", servers::show);
    route.put("/servers/{server}", servers::update);
    route.delete("/servers/{server}", servers::destroy);
    route.post("/servers/{server}/checks", server_checks::store);
    route.post("/servers/{server}/setups", server_setups::store);
    route.get("/servers/{server}/terminal", server_terminals::show);
    route.get("/servers/{server}/terminal/socket", terminal_sockets::show);
    route.post("/servers/{server}/s3", s3_installs::store);
    route.post("/servers/{server}/restores", server_restores::store);

    route.get("/proxies", proxies::index);
    route.post("/proxies", proxies::store);
    route.put("/proxies/{proxy}", proxies::update);
    route.delete("/proxies/{proxy}", proxies::destroy);
    route.post("/proxies/{proxy}/routes", proxy_routes::store);
    route.post("/proxies/{proxy}/syncs", proxy_syncs::store);

    route.get("/local-dns", local_dns::index);
    route.put("/local-dns/{proxy}", local_dns::update);

    route.get("/s3", s3_destinations::index);
    route.post("/s3", s3_destinations::store);
    route.get("/s3/{s3_destination}/edit", s3_destinations::edit);
    route.put("/s3/{s3_destination}", s3_destinations::update);
    route.delete("/s3/{s3_destination}", s3_destinations::destroy);
    route.post("/s3/{s3_destination}/checks", s3_destination_checks::store);
    route.put("/s3/{s3_destination}/priority", s3_destination_priorities::update);
    route.post("/servers/{server}/wireguard", server_wireguards::store);
    route.put("/servers/{server}/gateway", server_gateways::update);
    route.post("/network/syncs", network_syncs::store);

    route.get("/git", git_providers::index);
    route.post("/git", git_providers::store);
    route.delete("/git/{git_provider}", git_providers::destroy);
    route.get("/git/{git_provider}/repositories", git_repositories::index);

    route.get("/domains", domains::index);
    route.post("/domains/providers", dns_providers::store);
    route.delete("/domains/providers/{dns_provider}", dns_providers::destroy);
    route.get("/domains/{dns_provider}/zones/{zone}", zones::show);
    route.post("/domains/{dns_provider}/zones/{zone}/records", dns_records::store);
    route.put(
        "/domains/{dns_provider}/zones/{zone}/records/{record}",
        dns_records::update,
    );
    route.delete(
        "/domains/{dns_provider}/zones/{zone}/records/{record}",
        dns_records::destroy,
    );

    route.get("/ai", agents::index);
    route.post("/ai/pairings", agent_pairings::store);
    route.post("/ai/setup", agent_setups::store);
    route.put("/ai/harnesses", agent_harnesses::update);
    route.post("/ai/servers/{server}/instance", agent_instances::store);
    route.put("/ai/servers/{server}/main", agent_mains::update);
    route.post("/ai/servers/{server}/sign-in", agent_sign_ins::store);

    route.get("/settings", settings::show);
    route.put("/settings", settings::update);
    route.post("/accounts", accounts::store);
    route.post("/settings/totp", totp::store);
    route.delete("/settings/totp", totp::destroy);
    route.post("/passkeys/options", passkeys::create);
    route.post("/passkeys", passkeys::store);
    route.delete("/passkeys/{passkey}", passkeys::destroy);
}
