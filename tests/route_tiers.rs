//! Every page belongs to exactly one tier. A route added to the wrong group fails here.

use app::models::User;
use laravel::model::create;
use laravel::testing::prelude::*;

const SIGNED_IN: &[&str] = &["/", "/certificate-authority", "/search-engines/google/icon"];
const UNLOCKED: &[&str] = &[
    "/containers",
    "/projects",
    "/servers",
    "/proxies",
    "/local-dns",
    "/domains",
    "/ai",
    "/settings",
    "/appearance",
    "/containers/local/anything/logs",
    "/projects/1",
    "/apps/grafana",
    "/sso",
    "/services/1",
    "/s3",
    "/databases/1",
    "/databases/1/dump",
    "/git",
    "/git/1/repositories",
    "/backups",
    "/backups/restore-sheet",
    "/servers/1/terminal",
    "/servers/1/terminal/socket",
];
const UNLOCKED_POSTS: &[&str] = &[
    "/projects",
    "/projects/1/services",
    "/apps/grafana/installs",
    "/sso",
    "/sso/1/admin",
    "/services/1/deployments",
    "/services/1/stops",
    "/services/1/backups",
    "/backups/1/restores",
    "/servers/1/restores",
    "/services/1/databases",
    "/services/1/database-drafts",
    "/databases/1/deployments",
    "/databases/1/backups",
    "/database-backups/1/restores",
    "/backups",
    "/backups/recovery-key",
    "/servers",
    "/domains/providers",
    "/accounts",
    "/ai/pairings",
    "/ai/setup",
    "/ai/servers/1/instance",
    "/ai/servers/1/sign-in",
    "/passkeys/options",
    "/settings/totp",
    "/s3",
    "/s3/1/checks",
    "/servers/1/s3",
    "/proxies",
    "/proxies/1/routes",
    "/proxies/1/syncs",
    "/services/1/domains",
    "/services/1/sign-in",
    "/servers/1/wireguard",
    "/servers/local",
    "/network/syncs",
    "/git",
];
const UNLOCKED_PUTS: &[&str] = &["/home/widgets", "/settings", "/appearance", "/projects/1", "/servers/1"];

async fn user() -> laravel::Result<User> {
    create!(User {
        name: "Egor",
        email: "egor@example.test",
        password: "correct-horse"
    })
    .await
}

#[laravel::test]
async fn guests_are_sent_to_login(app: Application) -> laravel::Result<()> {
    user().await?;

    for path in SIGNED_IN.iter().chain(UNLOCKED) {
        app.get(path).await.assert_redirect_to("/login");
    }

    Ok(())
}

#[laravel::test]
async fn a_fresh_install_asks_for_the_first_account(app: Application) {
    app.get("/login").await.assert_redirect_to("/setup");
    app.get("/setup").await.assert_ok();
}

#[laravel::test]
async fn setup_is_closed_once_an_account_exists(app: Application) -> laravel::Result<()> {
    user().await?;

    app.get("/setup").await.assert_redirect_to("/login");

    Ok(())
}

#[laravel::test]
async fn a_login_alone_never_reaches_full_access(app: Application) -> laravel::Result<()> {
    let user = user().await?;

    for path in UNLOCKED {
        let page = app.get(path).acting_as(&user).await;
        page.assert_status(403);
        page.assert_inertia().component("Locked").url(path);
    }
    for path in UNLOCKED_POSTS {
        app.post(path).acting_as(&user).await.assert_status(403);
    }
    for path in UNLOCKED_PUTS {
        app.put(path).acting_as(&user).await.assert_status(403);
    }

    Ok(())
}

#[laravel::test]
async fn the_api_reports_versions(app: Application) {
    app.get("/api/version").await.assert_ok();
}
