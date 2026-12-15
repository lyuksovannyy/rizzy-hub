use app::models::{Project, Server, Service, User};
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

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

/// Port 1 on loopback refuses at once, so the background deploy fails fast.
async fn server(name: &str) -> laravel::Result<Server> {
    create!(Server {
        name,
        host: "127.0.0.1",
        port: 1,
        username: "podman",
        public_key: "",
        wg_address: Some("10.213.7.2"),
    })
    .await
}

#[laravel::test]
async fn the_sso_page_offers_setup_with_the_account_filled_in(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;

    app.get("/sso")
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Sso/Show")
        .has_count("providers", 0)
        .equals("admin.name", "Egor")
        .equals("admin.username", "egor")
        .equals("admin.email", "egor@example.test");
    app.get("/apps/authentik")
        .with_cookies_from(&session)
        .await
        .assert_redirect_to("/sso");

    Ok(())
}

#[laravel::test]
async fn setting_up_sso_installs_authentik_with_the_typed_admin(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home").await?;

    app.post("/sso")
        .with_cookies_from(&session)
        .form([
            ("server", home.uuid.to_string()),
            ("name", "Egor L".to_owned()),
            ("username", "egor".to_owned()),
            ("email", "egor@example.test".to_owned()),
            ("password", " a \"quoted\" secret ".to_owned()),
            ("password_confirmation", " a \"quoted\" secret ".to_owned()),
        ])
        .await
        .assert_redirect_to("/sso");

    let authentik = Service::query().first().await?.expect("installed");
    let env = authentik.variables();
    assert_eq!(env["FIRST_ADMIN_USERNAME"], "egor");
    assert_eq!(env["FIRST_ADMIN_NAME"], "Egor L");
    assert_eq!(
        env["FIRST_ADMIN_PASSWORD"], " a \"quoted\" secret ",
        "read back exactly"
    );
    let project = Project::find_or_fail(authentik.project_id).await?;
    assert_eq!(project.name, "Apps");

    app.get("/sso")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .has_count("providers", 1)
        .equals("providers.0.admin", "egor")
        .has_count("missing", 2);

    Ok(())
}

#[laravel::test]
async fn the_admin_needs_a_confirmed_password_and_a_plain_username(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home").await?;
    let form = |username: &str, password: &str, confirmation: &str| {
        [
            ("server", home.uuid.to_string()),
            ("name", "Egor".to_owned()),
            ("username", username.to_owned()),
            ("email", "egor@example.test".to_owned()),
            ("password", password.to_owned()),
            ("password_confirmation", confirmation.to_owned()),
        ]
    };

    app.post("/sso")
        .with_cookies_from(&session)
        .from("/sso")
        .form(form("egor", "short", "short"))
        .await
        .assert_redirect_back_with_errors(&["password"]);
    app.post("/sso")
        .with_cookies_from(&session)
        .from("/sso")
        .form(form("egor", "long enough one", "long enough two"))
        .await
        .assert_redirect_back_with_errors(&["password"]);
    app.post("/sso")
        .with_cookies_from(&session)
        .from("/sso")
        .form(form("egor; rm", "long enough one", "long enough one"))
        .await
        .assert_redirect_back_with_errors(&["username"]);
    app.post("/sso")
        .with_cookies_from(&session)
        .from("/sso")
        .form(form("akadmin", "long enough one", "long enough one"))
        .await
        .assert_redirect_back_with_errors(&["username"]);
    app.assert_database_count("services", 0).await;

    Ok(())
}

#[laravel::test]
async fn an_authentik_without_an_admin_gets_one_from_the_sso_page(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home").await?;
    let project = create!(Project { name: "Lab" }).await?;
    let authentik = create!(Service {
        project: &project,
        server_id: Some(home.id),
        name: "Authentik",
        app_name: "authentik-old",
        compose: "services:\n  server:\n    image: ghcr.io/goauthentik/server:2026.11.0\n",
        env: Some("ADMIN_PASSWORD=x\n"),
    })
    .await?;
    let form = |username: &str| {
        [
            ("name", "Egor".to_owned()),
            ("username", username.to_owned()),
            ("email", "egor@example.test".to_owned()),
            ("password", "long enough one".to_owned()),
            ("password_confirmation", "long enough one".to_owned()),
        ]
    };
    let path = format!("/sso/{}/admin", authentik.uuid);

    app.post(&path)
        .with_cookies_from(&session)
        .from("/sso")
        .form(form("akadmin"))
        .await
        .assert_redirect_back_with_errors(&["username"]);
    app.post(&path)
        .with_cookies_from(&session)
        .from("/sso")
        .form(form("egor"))
        .await
        .assert_redirect_to("/sso");

    let env = Service::find_or_fail(authentik.id).await?.variables();
    assert_eq!(env["ADMIN_PASSWORD"], "x");
    assert_eq!(env["FIRST_ADMIN_USERNAME"], "egor");
    assert_eq!(
        env["FIRST_ADMIN_PASSWORD"], "long enough one",
        "kept until Authentik answers"
    );

    app.post(&path)
        .with_cookies_from(&session)
        .from("/sso")
        .form(form("other"))
        .await
        .assert_redirect_back_with_errors(&["username"]);

    Ok(())
}

#[laravel::test]
async fn authentik_from_the_catalog_goes_through_the_sso_page(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home").await?;

    app.post("/apps/authentik/installs")
        .with_cookies_from(&session)
        .form([("server", home.uuid.to_string())])
        .await
        .assert_redirect_to("/sso");
    app.assert_database_count("services", 0).await;

    Ok(())
}
