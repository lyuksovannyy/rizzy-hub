use std::sync::atomic::{AtomicUsize, Ordering};

use app::models::{Server, User};
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

static APPS: AtomicUsize = AtomicUsize::new(0);

/// Each test gets its own key folder, since server IDs repeat across test databases...
fn app() -> Application {
    let dir = std::env::temp_dir().join(format!(
        "rizzy-hub-test-{}-{}",
        std::process::id(),
        APPS.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);

    app::testing::configure()
        .with_env("HUB_DATA_DIR", dir.to_string_lossy().into_owned())
        .create()
}

async fn unlocked(app: &Application) -> laravel::Result<TestResponse> {
    create!(User {
        name: "Egor",
        email: "egor@example.test",
        password: "correct-horse"
    })
    .await?;

    let login = app
        .post("/login")
        .form([("email", "egor@example.test"), ("password", "correct-horse")])
        .await;

    Ok(app
        .post("/unlock")
        .with_cookies_from(&login)
        .form([("password", "correct-horse")])
        .await)
}

async fn add(app: &Application, session: &TestResponse, name: &str, host: &str) -> laravel::Result<Server> {
    app.post("/servers")
        .with_cookies_from(session)
        .form([("name", name), ("host", host), ("username", "podman")])
        .await
        .assert_redirect();

    Server::query().filter(Server::name.eq(name)).first_or_fail().await
}

#[laravel::test(app = app)]
async fn every_new_server_gets_its_own_wireguard_address_and_key(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;

    let vps = add(&app, &session, "oracle", "203.0.113.9").await?;
    let nas = add(&app, &session, "nas", "192.168.1.20").await?;

    assert_eq!(vps.wg_address.as_deref(), Some("10.213.7.1"));
    assert_eq!(nas.wg_address.as_deref(), Some("10.213.7.2"));
    assert!(vps.wg_public_key.is_some());
    assert_ne!(vps.wg_public_key, nas.wg_public_key);
    assert!(!vps.wg_gateway);

    Ok(())
}

#[laravel::test(app = app)]
async fn there_is_only_ever_one_gateway(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let vps = add(&app, &session, "oracle", "203.0.113.9").await?;
    let home = add(&app, &session, "home", "192.168.1.10").await?;

    app.put(format!("/servers/{}/gateway", vps.id))
        .with_cookies_from(&session)
        .from("/servers")
        .form([("endpoint", "")])
        .await
        .assert_redirect_to("/servers");
    app.put(format!("/servers/{}/gateway", home.id))
        .with_cookies_from(&session)
        .from("/servers")
        .form([("endpoint", "home.example.net:51900")])
        .await
        .assert_redirect_to("/servers");

    let vps = Server::find_or_fail(vps.id).await?;
    let home = Server::find_or_fail(home.id).await?;
    assert!(!vps.wg_gateway);
    assert!(home.wg_gateway);
    assert_eq!(home.gateway_endpoint().unwrap(), "home.example.net:51900");

    Ok(())
}

#[laravel::test(app = app)]
async fn a_bad_gateway_endpoint_is_refused(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let vps = add(&app, &session, "oracle", "203.0.113.9").await?;

    app.put(format!("/servers/{}/gateway", vps.id))
        .with_cookies_from(&session)
        .from("/servers")
        .form([("endpoint", "-oProxyCommand=x")])
        .await
        .assert_redirect_to("/servers");

    assert!(!Server::find_or_fail(vps.id).await?.wg_gateway);

    Ok(())
}

#[laravel::test(app = app)]
async fn repointing_a_server_keeps_its_wireguard_address(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let nas = add(&app, &session, "nas", "192.168.1.20").await?;

    app.put(format!("/servers/{}", nas.id))
        .with_cookies_from(&session)
        .from(&format!("/servers/{}", nas.id))
        .form([("name", "nas"), ("host", "192.168.1.42"), ("username", "podman")])
        .await
        .assert_redirect_to(format!("/servers/{}", nas.id));

    let moved = Server::find_or_fail(nas.id).await?;
    assert_eq!(moved.host, "192.168.1.42");
    assert_eq!(moved.status, "new");
    assert_eq!(moved.wg_address, nas.wg_address);
    assert_eq!(moved.wg_public_key, nas.wg_public_key);

    Ok(())
}

#[laravel::test(app = app)]
async fn connecting_without_a_gateway_explains_what_to_do(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let nas = add(&app, &session, "nas", "192.168.1.20").await?;

    app.post(format!("/servers/{}/wireguard", nas.id))
        .with_cookies_from(&session)
        .from(&format!("/servers/{}", nas.id))
        .await
        .assert_redirect_to(format!("/servers/{}", nas.id));

    Ok(())
}
