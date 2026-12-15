use app::models::{Appearance, User};
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

async fn signed_in(app: &Application, unlock: bool) -> laravel::Result<TestResponse> {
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
    if !unlock {
        return Ok(login);
    }

    Ok(app
        .post("/unlock")
        .with_cookies_from(&login)
        .form([("password", "correct-horse")])
        .await)
}

fn look<'a>(overrides: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
    let mut fields = vec![
        ("panel_name", ""),
        ("theme", "dark"),
        ("accent", "emerald"),
        ("radius", "medium"),
        ("font", "system"),
        ("icon_style", "normal"),
        ("background_dim", "70"),
    ];
    for (key, value) in overrides {
        fields.retain(|(k, _)| k != key);
        fields.push((key, value));
    }
    fields
}

#[laravel::test]
async fn the_saved_look_reaches_the_first_paint(app: Application) -> laravel::Result<()> {
    let session = signed_in(&app, true).await?;

    app.put("/appearance")
        .with_cookies_from(&session)
        .form(look(&[
            ("panel_name", "  Home Base "),
            ("accent", "#1E90FF"),
            ("radius", "large"),
            ("font", "Inter"),
        ]))
        .await
        .assert_redirect();

    let appearance = Appearance::current().await?.expect("saved");
    assert_eq!(appearance.panel_name.as_deref(), Some("Home Base"));
    assert_eq!(appearance.accent, "#1e90ff");

    app.get("/")
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_see("--accent:#1e90ff;")
        .assert_see("--radius:1rem;")
        .assert_see("--font-body:");

    Ok(())
}

#[laravel::test]
async fn accents_and_fonts_that_could_break_out_of_css_are_refused(app: Application) -> laravel::Result<()> {
    let session = signed_in(&app, true).await?;

    app.put("/appearance")
        .with_cookies_from(&session)
        .form(look(&[("accent", "red;}body{display:none")]))
        .await
        .assert_redirect();
    app.put("/appearance")
        .with_cookies_from(&session)
        .form(look(&[("font", "x';}*{color:red")]))
        .await
        .assert_redirect();

    assert!(Appearance::current().await?.is_none());

    Ok(())
}

#[laravel::test]
async fn the_theme_switch_works_without_unlocking(app: Application) -> laravel::Result<()> {
    let session = signed_in(&app, false).await?;

    app.put("/appearance/theme")
        .with_cookies_from(&session)
        .form([("theme", "light")])
        .await
        .assert_redirect();
    assert_eq!(Appearance::current().await?.expect("saved").theme, "light");

    app.put("/appearance")
        .with_cookies_from(&session)
        .form(look(&[("theme", "system")]))
        .await
        .assert_redirect_to("/unlock");
    assert_eq!(Appearance::current().await?.expect("saved").theme, "light");

    Ok(())
}

#[laravel::test]
async fn a_missing_background_is_a_404(app: Application) -> laravel::Result<()> {
    app.get("/appearance/background").await.assert_not_found();
    app.get("/appearance/anything").await.assert_not_found();

    Ok(())
}

#[laravel::test]
async fn a_new_hub_is_set_in_geist(app: Application) -> laravel::Result<()> {
    let session = signed_in(&app, false).await?;

    app.get("/")
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_see("--font-body:'Geist Variable'");
    assert_eq!(Appearance::current_or_create().await?.font, "geist");

    Ok(())
}
