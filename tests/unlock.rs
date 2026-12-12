use app::models::User;
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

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
        .from("/unlock")
        .form([("password", "wrong")])
        .await;
    unlock.assert_redirect_back_with_errors(&["password"]);

    app.get("/settings")
        .with_cookies_from(&unlock)
        .await
        .assert_redirect_to("/unlock");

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

    app.get("/settings")
        .with_cookies_from(&unlock)
        .await
        .assert_redirect_to("/unlock");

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
        .assert_redirect_to("/unlock");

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

    app.get("/settings")
        .with_cookies_from(&lock)
        .await
        .assert_redirect_to("/unlock");

    Ok(())
}
