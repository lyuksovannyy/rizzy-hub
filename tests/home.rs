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
async fn a_new_startpage_shows_search_and_bookmarks(app: Application) -> laravel::Result<()> {
    signed_in(&app).await?;

    let user = User::query().first().await?.expect("user");
    let kinds: Vec<_> = user.widgets().into_iter().map(|w| w.kind).collect();
    assert_eq!(kinds, ["search", "bookmarks"]);

    Ok(())
}

#[laravel::test]
async fn widgets_snap_to_the_grid_and_stay_on_the_page(app: Application) -> laravel::Result<()> {
    let session = signed_in(&app).await?;

    app.put("/home/widgets")
        .with_cookies_from(&session)
        .json(serde_json::json!({ "widgets": [
            { "kind": "clock", "x": 0.01, "y": 0.0, "w": 0.249, "h": 0.25 },
            { "kind": "notes", "x": 0.9, "y": 0.9, "w": 0.5, "h": 0.5 },
        ]}))
        .await
        .assert_redirect();

    let user = User::query().first().await?.expect("user");
    let rects: Vec<_> = user
        .widgets()
        .into_iter()
        .map(|w| (w.kind, w.x, w.y, w.w, w.h))
        .collect();
    assert_eq!(
        rects,
        [
            ("clock".into(), 0.0, 0.0, 0.25, 0.25),
            ("notes".into(), 0.5, 0.5, 0.5, 0.5),
        ]
    );

    Ok(())
}

#[laravel::test]
async fn duplicate_and_overlapping_widgets_are_dropped(app: Application) -> laravel::Result<()> {
    let session = signed_in(&app).await?;

    app.put("/home/widgets")
        .with_cookies_from(&session)
        .json(serde_json::json!({ "widgets": [
            { "kind": "clock", "x": 0.0, "y": 0.0, "w": 0.5, "h": 0.5 },
            { "kind": "notes", "x": 0.25, "y": 0.25, "w": 0.5, "h": 0.5 },
            { "kind": "clock", "x": 0.5, "y": 0.5, "w": 0.5, "h": 0.5 },
            { "kind": "servers", "x": 0.5, "y": 0.0, "w": 0.5, "h": 0.5 },
        ]}))
        .await
        .assert_redirect();

    let user = User::query().first().await?.expect("user");
    let kinds: Vec<_> = user.widgets().into_iter().map(|w| w.kind).collect();
    assert_eq!(kinds, ["clock", "servers"]);

    Ok(())
}

#[laravel::test]
async fn unknown_widgets_and_positions_off_the_page_are_refused(app: Application) -> laravel::Result<()> {
    let session = signed_in(&app).await?;

    for widget in [
        serde_json::json!({ "kind": "iframe-anything", "x": 0.0, "y": 0.0, "w": 0.5, "h": 0.5 }),
        serde_json::json!({ "kind": "clock", "x": 1.5, "y": 0.0, "w": 0.5, "h": 0.5 }),
        serde_json::json!({ "kind": "clock", "x": 0.0, "y": -0.1, "w": 0.5, "h": 0.5 }),
    ] {
        app.put("/home/widgets")
            .with_cookies_from(&session)
            .json(serde_json::json!({ "widgets": [widget] }))
            .await
            .assert_status(422);
    }

    let user = User::query().first().await?.expect("user");
    assert_eq!(user.widgets().len(), 2, "still the default layout");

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
