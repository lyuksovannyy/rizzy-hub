use app::models::{Deployment, Project, Service, User};
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

async fn signed_in(app: &Application) -> laravel::Result<TestResponse> {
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
async fn the_startpage_layout_is_kept_per_user_without_duplicates(app: Application) -> laravel::Result<()> {
    let session = signed_in(&app).await?;

    app.put("/home/widgets")
        .with_cookies_from(&session)
        .json(serde_json::json!({ "widgets": [
            { "kind": "clock", "size": "small" },
            { "kind": "notes", "size": "large" },
            { "kind": "clock", "size": "large" },
        ]}))
        .await
        .assert_redirect();

    let user = User::query().first().await?.expect("user");
    let kinds: Vec<_> = user.widgets().into_iter().map(|w| (w.kind, w.size)).collect();
    assert_eq!(
        kinds,
        [("clock".into(), "small".into()), ("notes".into(), "large".into())]
    );

    Ok(())
}

#[laravel::test]
async fn unknown_widgets_are_refused(app: Application) -> laravel::Result<()> {
    let session = signed_in(&app).await?;

    app.put("/home/widgets")
        .with_cookies_from(&session)
        .json(serde_json::json!({ "widgets": [{ "kind": "iframe-anything", "size": "small" }] }))
        .await
        .assert_status(422);

    let user = User::query().first().await?.expect("user");
    assert_eq!(user.widgets().len(), 8, "still the default layout");

    Ok(())
}

#[laravel::test]
async fn the_note_saves_and_clears(app: Application) -> laravel::Result<()> {
    let session = signed_in(&app).await?;

    app.put("/home/note")
        .with_cookies_from(&session)
        .form([("note", "renew the domain")])
        .await
        .assert_redirect();
    assert_eq!(
        User::query().first().await?.expect("user").home_note.as_deref(),
        Some("renew the domain")
    );

    app.put("/home/note")
        .with_cookies_from(&session)
        .form([("note", "  ")])
        .await
        .assert_redirect();
    assert_eq!(User::query().first().await?.expect("user").home_note, None);

    Ok(())
}

#[laravel::test]
async fn projects_and_deploys_reach_the_startpage_only_once_unlocked(app: Application) -> laravel::Result<()> {
    let session = signed_in(&app).await?;
    let project = create!(Project { name: "Lab" }).await?;
    let service = create!(Service {
        project: &project,
        server_id: None,
        name: "Blog",
        app_name: "blog-abc123",
        compose: "services:\n  web:\n    image: nginx\n",
        status: "failed",
    })
    .await?;
    create!(Deployment {
        service: &service,
        action: "deploy",
        status: "failed",
    })
    .await?;

    app.get("/")
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("overview", serde_json::Value::Null)
        .equals("deployments", serde_json::Value::Null);

    let unlocked = app
        .post("/unlock")
        .with_cookies_from(&session)
        .form([("password", "correct-horse")])
        .await;
    app.get("/")
        .with_cookies_from(&unlocked)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("overview.projects", 1)
        .equals("overview.failed", 1)
        .equals("deployments.0.service.name", "Blog");

    Ok(())
}
