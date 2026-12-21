use app::models::{Project, User};
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::json;

async fn logged_in(app: &Application) -> laravel::Result<TestResponse> {
    create!(User {
        name: "Egor",
        email: "egor@example.test",
        password: "correct-horse"
    })
    .await?;

    Ok(app
        .post("/login")
        .form([("email", "egor@example.test"), ("password", "correct-horse")])
        .await)
}

#[laravel::test]
async fn the_password_unlocks_full_access(app: Application) -> laravel::Result<()> {
    let login = logged_in(&app).await?;

    let unlock = app
        .post("/unlock")
        .with_cookies_from(&login)
        .form([("password", "correct-horse")])
        .await;
    unlock.assert_redirect_to("/").assert_cookie_present("hub_unlock");

    app.get("/settings").with_cookies_from(&unlock).await.assert_ok();

    Ok(())
}

#[laravel::test]
async fn a_wrong_password_does_not_unlock(app: Application) -> laravel::Result<()> {
    let login = logged_in(&app).await?;

    let unlock = app
        .post("/unlock")
        .with_cookies_from(&login)
        .from("/")
        .form([("password", "wrong")])
        .await;
    unlock.assert_redirect_back_with_errors(&["password"]);

    app.get("/settings").with_cookies_from(&unlock).await.assert_status(403);

    Ok(())
}

#[laravel::test]
async fn an_hour_without_activity_locks_again(app: Application) -> laravel::Result<()> {
    let login = logged_in(&app).await?;
    let unlock = app
        .post("/unlock")
        .with_cookies_from(&login)
        .form([("password", "correct-horse")])
        .await;

    app.travel(61.minutes());

    app.get("/settings").with_cookies_from(&unlock).await.assert_status(403);

    Ok(())
}

#[laravel::test]
async fn the_session_alone_is_not_enough_without_the_unlock_cookie(app: Application) -> laravel::Result<()> {
    let login = logged_in(&app).await?;
    let unlock = app
        .post("/unlock")
        .with_cookies_from(&login)
        .form([("password", "correct-horse")])
        .await;

    app.get("/settings")
        .with_cookies_from(&unlock)
        .cookie("hub_unlock", "forged")
        .await
        .assert_status(403);

    Ok(())
}

#[laravel::test]
async fn lock_now_ends_full_access(app: Application) -> laravel::Result<()> {
    let login = logged_in(&app).await?;
    let unlock = app
        .post("/unlock")
        .with_cookies_from(&login)
        .form([("password", "correct-horse")])
        .await;

    let lock = app.delete("/unlock").with_cookies_from(&unlock).await;
    lock.assert_redirect_to("/");

    app.get("/settings").with_cookies_from(&lock).await.assert_status(403);

    Ok(())
}

#[laravel::test]
async fn a_locked_page_keeps_its_url_and_shows_nothing_of_the_page(app: Application) -> laravel::Result<()> {
    let login = logged_in(&app).await?;

    let locked = app.get("/settings").with_cookies_from(&login).await;
    locked.assert_status(403);
    let page = locked.assert_inertia();
    page.component("Locked")
        .url("/settings")
        .equals("unlockedUntil", serde_json::Value::Null)
        .equals("unlockMethods", json!({ "passkeys": false, "totp": false }));

    let mut props: Vec<&str> = page.page().props.keys().map(String::as_str).collect();
    props.sort_unstable();
    assert_eq!(
        props,
        [
            "appearance",
            "apps",
            "auth",
            "errors",
            "head",
            "name",
            "status",
            "unlockMethods",
            "unlockPrompt",
            "unlockedUntil"
        ]
    );

    Ok(())
}

#[laravel::test]
async fn an_inertia_visit_to_a_locked_page_gets_the_locked_page(app: Application) -> laravel::Result<()> {
    let login = logged_in(&app).await?;

    let version = app
        .get("/")
        .with_cookies_from(&login)
        .await
        .assert_inertia()
        .page()
        .version
        .clone();

    let locked = app
        .get("/servers")
        .with_cookies_from(&login)
        .header("X-Inertia", "true")
        .header("X-Inertia-Version", &version)
        .await;
    locked.assert_status(403).assert_header("x-inertia", "true");
    locked.assert_inertia().component("Locked").url("/servers");

    Ok(())
}

#[laravel::test]
async fn unlocking_goes_to_the_page_that_was_asked_for(app: Application) -> laravel::Result<()> {
    let login = logged_in(&app).await?;

    let unlock = app
        .post("/unlock")
        .with_cookies_from(&login)
        .form([("password", "correct-horse"), ("to", "/settings?tab=security")])
        .await;
    unlock.assert_redirect_to("/settings?tab=security");

    app.get("/settings")
        .with_cookies_from(&unlock)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Settings");

    Ok(())
}

#[laravel::test]
async fn the_locked_page_reloads_itself_after_unlocking(app: Application) -> laravel::Result<()> {
    let login = logged_in(&app).await?;

    app.post("/unlock")
        .with_cookies_from(&login)
        .header("X-Inertia", "true")
        .json(json!({ "password": "correct-horse", "to": "/servers", "reload": true }))
        .await
        .assert_status(409)
        .assert_header("x-inertia-location", "/servers");

    Ok(())
}

#[laravel::test]
async fn unlocking_never_leaves_the_hub(app: Application) -> laravel::Result<()> {
    for to in [
        "https://evil.example/",
        "//evil.example/",
        "/\\evil.example/",
        "evil.example",
        "javascript:alert(1)",
    ] {
        let login = logged_in(&app).await?;

        app.post("/unlock")
            .with_cookies_from(&login)
            .form([("password", "correct-horse"), ("to", to)])
            .await
            .assert_redirect_to("/");

        User::query().delete().await?;
    }

    Ok(())
}

#[laravel::test]
async fn a_locked_change_never_reaches_its_handler(app: Application) -> laravel::Result<()> {
    let login = logged_in(&app).await?;

    app.post("/projects")
        .with_cookies_from(&login)
        .form([("name", "Sneaky")])
        .await
        .assert_status(403);
    assert_eq!(Project::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn a_locked_inertia_form_goes_back_and_asks_to_unlock(app: Application) -> laravel::Result<()> {
    let login = logged_in(&app).await?;

    let back = app
        .post("/projects")
        .with_cookies_from(&login)
        .from("/projects")
        .header("X-Inertia", "true")
        .form([("name", "Sneaky")])
        .await;
    back.assert_status(303).assert_redirect_to("/projects");
    assert_eq!(Project::query().count().await?, 0);

    app.get("/")
        .with_cookies_from(&back)
        .await
        .assert_inertia()
        .satisfies("unlockPrompt", |prompt: String| prompt.contains("Unlock"));

    Ok(())
}

#[laravel::test]
async fn locked_downloads_and_json_get_a_plain_refusal(app: Application) -> laravel::Result<()> {
    let login = logged_in(&app).await?;

    app.get("/databases/1/dump")
        .with_cookies_from(&login)
        .header("Accept", "application/json")
        .await
        .assert_status(403);
    app.get("/servers/1/terminal/socket")
        .with_cookies_from(&login)
        .header("Upgrade", "websocket")
        .header("Connection", "Upgrade")
        .await
        .assert_status(403);

    Ok(())
}

#[laravel::test]
async fn unlocked_pages_skip_the_unlock_methods(app: Application) -> laravel::Result<()> {
    let login = logged_in(&app).await?;
    let unlock = app
        .post("/unlock")
        .with_cookies_from(&login)
        .form([("password", "correct-horse")])
        .await;

    app.get("/")
        .with_cookies_from(&unlock)
        .await
        .assert_inertia()
        .equals("unlockMethods", serde_json::Value::Null);

    Ok(())
}

#[laravel::test]
async fn five_misses_a_minute_refuse_even_the_right_password(app: Application) -> laravel::Result<()> {
    let login = logged_in(&app).await?;
    for _ in 0..5 {
        app.post("/unlock")
            .with_cookies_from(&login)
            .from("/")
            .form([("password", "wrong")])
            .await
            .assert_redirect_back_with_errors(&["password"]);
    }

    let unlock = app
        .post("/unlock")
        .with_cookies_from(&login)
        .from("/")
        .form([("password", "correct-horse")])
        .await;
    unlock.assert_redirect_back_with_errors(&["password"]);

    app.get("/settings").with_cookies_from(&unlock).await.assert_status(403);

    Ok(())
}
