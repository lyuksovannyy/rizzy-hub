//! Every page belongs to exactly one tier. A route added to the wrong group fails here.

use app::models::User;
use laravel::model::create;
use laravel::testing::prelude::*;

const SIGNED_IN: &[&str] = &["/", "/certificate-authority", "/search-engines/google/icon"];
/// One area of the unlocked tier, named after its file in `src/routes/web/`. Paths are written as registered.
struct Area {
    gets: &'static [&'static str],
    posts: &'static [&'static str],
    puts: &'static [&'static str],
}

const UNLOCKED: &[Area] = &[
    AI, APPS, BACKUPS, CONTAINERS, GIT, NETWORK, PROJECTS, SERVERS, SETTINGS, SSO,
];

const AI: Area = Area {
    gets: &["/ai"],
    posts: &[
        "/ai/pairings",
        "/ai/setup",
        "/ai/servers/{server}/instance",
        "/ai/servers/{server}/sign-in",
    ],
    puts: &["/ai/harnesses", "/ai/servers/{server}/main"],
};

const APPS: Area = Area {
    gets: &["/apps/{app}"],
    posts: &["/apps/{app}/installs"],
    puts: &[],
};

const BACKUPS: Area = Area {
    gets: &["/backups", "/backups/restore-sheet", "/s3", "/s3/{s3_destination}/edit"],
    posts: &[
        "/services/{service}/backups",
        "/backups/{backup}/restores",
        "/databases/{database}/backups",
        "/database-backups/{database_backup}/restores",
        "/backups",
        "/backups/recovery-key",
        "/s3",
        "/s3/{s3_destination}/checks",
    ],
    puts: &[
        "/services/{service}/backup-schedule",
        "/databases/{database}/backup-schedule",
        "/s3/{s3_destination}",
        "/s3/{s3_destination}/priority",
    ],
};

const CONTAINERS: Area = Area {
    gets: &["/containers", "/containers/{server}/{name}/logs"],
    posts: &["/containers/{server}/{name}/actions"],
    puts: &[],
};

const GIT: Area = Area {
    gets: &["/git", "/git/{git_provider}/repositories"],
    posts: &["/git"],
    puts: &[],
};

const NETWORK: Area = Area {
    gets: &[
        "/proxies",
        "/local-dns",
        "/domains",
        "/domains/{dns_provider}/zones/{zone}",
    ],
    posts: &[
        "/proxies",
        "/proxies/{proxy}/routes",
        "/proxies/{proxy}/syncs",
        "/servers/{server}/wireguard",
        "/network/syncs",
        "/domains/providers",
        "/domains/{dns_provider}/zones/{zone}/records",
    ],
    puts: &[
        "/proxies/{proxy}",
        "/local-dns/{proxy}",
        "/servers/{server}/gateway",
        "/domains/{dns_provider}/zones/{zone}/records/{record}",
    ],
};

const PROJECTS: Area = Area {
    gets: &[
        "/projects",
        "/projects/{project}",
        "/services/{service}",
        "/databases/{database}",
        "/databases/{database}/dump",
    ],
    posts: &[
        "/projects",
        "/projects/{project}/services",
        "/services/{service}/deployments",
        "/services/{service}/stops",
        "/services/{service}/domains",
        "/services/{service}/databases",
        "/services/{service}/database-drafts",
        "/databases/{database}/deployments",
    ],
    puts: &[
        "/projects/{project}",
        "/services/{service}",
        "/services/{service}/git-source",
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
        "/servers/{server}/s3",
        "/servers/{server}/restores",
    ],
    puts: &["/servers/{server}"],
};

const SETTINGS: Area = Area {
    gets: &["/appearance", "/settings", "/settings/sign-in"],
    posts: &[
        "/accounts",
        "/settings/totp",
        "/settings/sso-providers",
        "/settings/sso-providers/{sso_provider}/identities",
        "/passkeys/options",
        "/passkeys",
    ],
    puts: &[
        "/home/widgets",
        "/appearance",
        "/settings",
        "/settings/sso-providers/{sso_provider}",
    ],
};

const SSO: Area = Area {
    gets: &["/sso"],
    posts: &["/sso", "/services/{service}/sign-in"],
    puts: &["/service-domains/{service_domain}/guard", "/sso/{service}"],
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

    for path in SIGNED_IN {
        app.get(path).await.assert_redirect_to("/login");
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
    }

    Ok(())
}

#[laravel::test]
async fn every_unlocked_page_and_post_is_listed(app: Application) {
    let gets: Vec<_> = UNLOCKED.iter().flat_map(|area| area.gets).copied().collect();
    let posts: Vec<_> = UNLOCKED.iter().flat_map(|area| area.posts).copied().collect();

    assert_listed(&app, "GET", gets);
    assert_listed(&app, "POST", posts);
}

fn assert_listed(app: &Application, method: &str, mut listed: Vec<&str>) {
    let mut registered: Vec<&str> = app
        .routes()
        .iter()
        .filter(|route| {
            route
                .methods
                .iter()
                .any(|answered| answered == method || answered == "ANY")
        })
        .filter(|route| route.middleware.iter().any(|name| name.ends_with("::require_unlock")))
        .map(|route| route.uri.as_str())
        .collect();
    registered.sort_unstable();
    listed.sort_unstable();

    assert_eq!(
        listed, registered,
        "the {method} paths listed here (left) must match the unlocked tier in src/routes/web/ (right)"
    );
}

#[laravel::test]
async fn the_api_reports_versions(app: Application) {
    app.get("/api/version").await.assert_ok();
}
