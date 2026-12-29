//! Every route belongs to exactly one tier. One that is new, or in another group than listed, fails here.

use app::models::User;
use laravel::model::create;
use laravel::testing::prelude::*;

/// Open to anyone who can reach the hub. Each checks for itself whatever it needs.
const PUBLIC: &[&str] = &[
    "GET /appearance/{file}",
    "GET /auth/sso/callback",
    "GET /api/version",
    "POST /api/git/webhooks/{service}",
    // The 404 pages...
    "GET /{fallback}",
    "GET /api/{fallback}",
    // The framework's own...
    "GET /_workflow/resume",
    "POST /_workflow/resume",
    "POST /broadcasting/auth",
];

/// Only while signed out.
const GUEST: &[&str] = &[
    "GET /setup",
    "POST /setup",
    "GET /login",
    "POST /login",
    "GET /auth/sso/{sso_provider}/redirect",
];

/// The startpage and personal data: never a server, an agent or another account.
const SIGNED_IN: &[&str] = &[
    "GET /",
    "GET /certificate-authority",
    "GET /container-icons/{service}/{name}",
    "GET /search-engines/{engine}/icon",
    "PUT /appearance/theme",
    "PUT /home/note",
    "POST /bookmarks",
    "PUT /bookmarks/{bookmark}",
    "DELETE /bookmarks/{bookmark}",
    "PUT /bookmark-groups",
    "DELETE /bookmark-groups",
    "POST /panels",
    "DELETE /panels/{panel}",
    "POST /unlock",
    "DELETE /unlock",
    "POST /unlock/passkey/options",
    "POST /unlock/passkey",
    "POST /logout",
];

/// One area of the unlocked tier, named after its file in `src/routes/web/`. Paths are written as registered.
struct Area {
    gets: &'static [&'static str],
    posts: &'static [&'static str],
    puts: &'static [&'static str],
    deletes: &'static [&'static str],
}

const UNLOCKED: &[Area] = &[
    AI, APPS, BACKUPS, CONTAINERS, GIT, NETWORK, PROJECTS, SERVERS, SETTINGS, SSO,
];

const AI: Area = Area {
    gets: &["/ai"],
    posts: &[
        "/ai/pairings",
        "/ai/servers/{server}/instance",
        "/ai/servers/{server}/sign-in",
    ],
    puts: &["/ai/harnesses", "/ai/servers/{server}/main"],
    deletes: &["/ai/servers/{server}/instance"],
};

const APPS: Area = Area {
    gets: &["/apps", "/apps/{app}"],
    posts: &["/apps/garage/installs", "/apps/{app}/installs"],
    puts: &[],
    deletes: &["/apps/garage/installs/{s3_destination}"],
};

const BACKUPS: Area = Area {
    gets: &[
        "/backup-uploads/{upload}",
        "/backups",
        "/backups/restore-sheet",
        "/backups/{backup}/comparison",
        "/backups/{backup}/download",
        "/backups/{backup}/dumps/{file}",
        "/backups/{backup}/log",
        "/database-backups/{database_backup}/download",
        "/database-backups/{database_backup}/log",
        "/hub-backups/{hub_backup}/download",
        "/hub-backups/{hub_backup}/log",
        "/s3",
    ],
    posts: &[
        "/services/{service}/backups",
        "/services/{service}/backup-uploads",
        "/backup-uploads/{upload}/completions",
        "/backups/{backup}/restores",
        "/backups/{backup}/retries",
        "/databases/{database}/backups",
        "/database-backups/{database_backup}/restores",
        "/backups",
        "/backups/recovery-key",
        "/s3",
        "/s3/{s3_destination}/checks",
    ],
    puts: &[
        "/backup-uploads/{upload}/parts",
        "/services/{service}/backup-schedule",
        "/projects/{project}/backup-settings",
        "/databases/{database}/backup-schedule",
        "/s3/{s3_destination}",
        "/s3/{s3_destination}/priority",
    ],
    deletes: &["/backup-uploads/{upload}", "/backups/{backup}", "/s3/{s3_destination}"],
};

const CONTAINERS: Area = Area {
    gets: &[
        "/containers",
        "/containers/{server}/{name}/logs",
        "/containers/{server}/{name}/logs/stream",
        "/containers/{server}/{name}/terminal",
        "/containers/{server}/{name}/terminal/socket",
        "/images",
        "/volumes",
        "/volumes/{server}/{volume}/files",
        "/volumes/{server}/{volume}/files/content",
        "/volumes/{server}/{volume}/files/download",
        "/volumes/{server}/{volume}/terminal",
        "/volumes/{server}/{volume}/terminal/socket",
    ],
    posts: &[
        "/containers/{server}/{name}/actions",
        "/images/{server}/cleanups",
        "/volumes/{server}/{volume}/files",
    ],
    puts: &[
        "/volumes/{server}/{volume}/files",
        "/volumes/{server}/{volume}/files/content",
    ],
    deletes: &["/volumes/{server}/{volume}", "/volumes/{server}/{volume}/files"],
};

const GIT: Area = Area {
    gets: &["/git", "/git/{git_provider}/repositories", "/git-files"],
    posts: &["/git"],
    puts: &[],
    deletes: &["/git/{git_provider}"],
};

const NETWORK: Area = Area {
    gets: &[
        "/hosts",
        "/hostnames",
        "/proxies",
        "/middlewares",
        "/proxies/{proxy}/port-checks",
        "/middleware-choices",
        "/local-dns",
        "/domains",
        "/domains/{dns_provider}/zones/{zone}",
    ],
    posts: &[
        "/proxies",
        "/middlewares",
        "/proxies/{proxy}/routes",
        "/proxies/{proxy}/syncs",
        "/servers/{server}/wireguard",
        "/network/syncs",
        "/domains/providers",
        "/domains/{dns_provider}/zones/{zone}/records",
    ],
    puts: &[
        "/proxies/{proxy}",
        "/middlewares/{middleware}",
        "/local-dns/{proxy}",
        "/servers/{server}/gateway",
        "/domains/{dns_provider}/zones/{zone}/records/{record}",
    ],
    deletes: &[
        "/proxies/{proxy}",
        "/middlewares/{middleware}",
        "/lost-proxies/{proxy}",
        "/domains/providers/{dns_provider}",
        "/domains/{dns_provider}/zones/{zone}/records/{record}",
    ],
};

const PROJECTS: Area = Area {
    gets: &[
        "/search",
        "/projects",
        "/projects/{project}",
        "/services/{service}",
        "/services/{service}/files",
        "/services/{service}/files/{*path}",
        "/services/{service}/port-checks",
        "/deployments",
        "/deployments/{deployment}/log",
        "/deployments/{deployment}/snapshot",
        "/deployments/{deployment}/rollback",
        "/database-engines/{engine}/versions",
        "/databases/{database}",
        "/databases/{database}/dump",
    ],
    posts: &[
        "/projects",
        "/projects/{project}/services",
        "/services/{service}/deployments",
        "/deployments/{deployment}/cancels",
        "/deployments/{deployment}/rollbacks",
        "/deployments/{deployment}/settings",
        "/services/{service}/stops",
        "/services/{service}/image-checks",
        "/services/{service}/image-updates",
        "/services/{service}/domains",
        "/services/{service}/databases",
        "/services/{service}/compose-edits",
        "/services/{service}/text-drafts",
        "/databases/{database}/deployments",
    ],
    puts: &[
        "/projects/{project}",
        "/services/{service}",
        "/services/{service}/details",
        "/services/{service}/git-source",
        "/services/{service}/files/{*path}",
        "/service-domains/{service_domain}",
    ],
    deletes: &[
        "/projects/{project}",
        "/services/{service}",
        "/services/{service}/git-source",
        "/services/{service}/files/{*path}",
        "/service-domains/{service_domain}",
        "/databases/{database}",
    ],
};

const SERVERS: Area = Area {
    gets: &[
        "/servers",
        "/servers/{server}",
        "/servers/{server}/terminal",
        "/servers/{server}/terminal/socket",
    ],
    posts: &[
        "/servers",
        "/servers/local",
        "/servers/{server}/checks",
        "/servers/{server}/setups",
        "/servers/{server}/restores",
    ],
    puts: &["/servers/{server}", "/servers/{server}/details"],
    deletes: &["/servers/{server}"],
};

const SETTINGS: Area = Area {
    gets: &[
        "/appearance",
        "/notifications",
        "/notifications/recent",
        "/settings",
        "/settings/accounts",
        "/settings/maintenance",
        "/settings/notifications",
        "/settings/sign-in",
    ],
    posts: &[
        "/notifications/reads",
        "/settings/notification-channels",
        "/settings/notification-channels/{notification_channel}/tests",
        "/settings/accounts",
        "/settings/maintenance/cleanups",
        "/settings/maintenance/image-checks",
        "/settings/totp",
        "/settings/sso-enforcement",
        "/settings/sso-providers",
        "/settings/sso-providers/{sso_provider}/checks",
        "/settings/sso-providers/{sso_provider}/identities",
        "/passkeys/options",
        "/passkeys",
    ],
    puts: &[
        "/home/widgets",
        "/appearance",
        "/settings",
        "/settings/maintenance",
        "/settings/notification-channels/{notification_channel}",
        "/settings/password",
        "/settings/sso-providers/{sso_provider}",
    ],
    deletes: &[
        "/settings/accounts/{user}",
        "/settings/notification-channels/{notification_channel}",
        "/settings/sessions",
        "/settings/sessions/{session}",
        "/settings/sso-enforcement",
        "/settings/sso-providers/{sso_provider}",
        "/settings/sso-identities/{sso_identity}",
        "/settings/totp",
        "/passkeys/{passkey}",
    ],
};

const SSO: Area = Area {
    gets: &["/sso"],
    posts: &["/sso", "/sso/{service}/outposts", "/sso/{service}/wirings"],
    puts: &["/sso/{service}"],
    deletes: &[
        "/outposts/{outpost}",
        "/service-domains/{service_domain}/guard",
        "/services/{service}/sign-in",
        "/sso-wirings/{sso_wiring}",
    ],
};

/// A request path for a registered URI. The gate runs before model binding, so any value fills a parameter.
fn path(uri: &str) -> String {
    uri.split('/')
        .map(|segment| if segment.starts_with('{') { "1" } else { segment })
        .collect::<Vec<_>>()
        .join("/")
}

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

    for uri in SIGNED_IN.iter().filter_map(|route| route.strip_prefix("GET ")) {
        app.get(path(uri)).await.assert_redirect_to("/login");
    }
    for uri in UNLOCKED.iter().flat_map(|area| area.gets) {
        app.get(path(uri)).await.assert_redirect_to("/login");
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

    for area in UNLOCKED {
        for uri in area.gets {
            let path = path(uri);
            let page = app.get(&path).acting_as(&user).await;
            page.assert_status(403);
            page.assert_inertia().component("Locked").url(&path);
        }
        for uri in area.posts {
            app.post(path(uri)).acting_as(&user).await.assert_status(403);
        }
        for uri in area.puts {
            app.put(path(uri)).acting_as(&user).await.assert_status(403);
        }
        for uri in area.deletes {
            app.delete(path(uri)).acting_as(&user).await.assert_status(403);
        }
    }

    Ok(())
}

#[laravel::test]
async fn every_route_is_listed_in_its_tier(app: Application) {
    let mut listed = Vec::new();
    for (tier, routes) in [("public", PUBLIC), ("guest", GUEST), ("signed in", SIGNED_IN)] {
        listed.extend(routes.iter().map(|route| format!("{tier}: {route}")));
    }
    for area in UNLOCKED {
        for (method, uris) in [
            ("GET", area.gets),
            ("POST", area.posts),
            ("PUT", area.puts),
            ("DELETE", area.deletes),
        ] {
            listed.extend(uris.iter().map(|uri| format!("unlocked: {method} {uri}")));
        }
    }
    let mut registered: Vec<String> = app
        .routes()
        .iter()
        .flat_map(|route| {
            let tier = tier(&route.middleware);
            route
                .methods
                .iter()
                .filter(|method| *method != "HEAD")
                .map(move |method| format!("{tier}: {method} {}", route.uri))
        })
        .collect();
    listed.sort_unstable();
    registered.sort_unstable();

    let missing: Vec<_> = registered.iter().filter(|route| !listed.contains(route)).collect();
    let gone: Vec<_> = listed.iter().filter(|route| !registered.contains(route)).collect();
    assert!(
        missing.is_empty() && gone.is_empty(),
        "registered but not listed here: {missing:#?}\nlisted here but not registered: {gone:#?}"
    );
}

/// The tier a route really has, by the middleware in front of it.
fn tier<T: AsRef<str>>(middleware: &[T]) -> &'static str {
    let has = |name: &str| {
        middleware
            .iter()
            .any(|full| full.as_ref().rsplit("::").next() == Some(name))
    };

    match (
        has("Authenticate"),
        has("require_unlock"),
        has("RedirectIfAuthenticated"),
    ) {
        (true, true, _) => "unlocked",
        (true, false, _) => "signed in",
        (false, true, _) => "unlocked without a login",
        (false, false, true) => "guest",
        (false, false, false) => "public",
    }
}

#[laravel::test]
async fn the_api_reports_versions(app: Application) {
    app.get("/api/version").await.assert_ok();
}
