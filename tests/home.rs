use app::models::{Bookmark, Deployment, HomeWidget, Panel, Project, Server, Service, User};
use laravel::db::Json;
use laravel::http::client;
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::json;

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

async fn unlocked(app: &Application) -> laravel::Result<TestResponse> {
    let session = signed_in(app).await?;

    Ok(app
        .post("/unlock")
        .with_cookies_from(&session)
        .form([("password", "correct-horse")])
        .await)
}

/// Saves a layout the way an unlocked session does, then hands back a locked session.
async fn locked_with(app: &Application, widgets: serde_json::Value) -> laravel::Result<TestResponse> {
    let session = unlocked_with(app, widgets).await?;

    Ok(app.delete("/unlock").with_cookies_from(&session).await)
}

async fn unlocked_with(app: &Application, widgets: serde_json::Value) -> laravel::Result<TestResponse> {
    let session = unlocked(app).await?;
    app.put("/home/widgets")
        .with_cookies_from(&session)
        .json(json!({ "widgets": widgets }))
        .await
        .assert_redirect();

    Ok(session)
}

async fn hub_with_a_failed_deploy() -> laravel::Result<()> {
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
    create!(Server {
        name: "edge",
        host: "203.0.113.7",
        username: "deploy",
        public_key: "",
    })
    .await?;

    Ok(())
}

#[laravel::test]
async fn a_new_startpage_shows_search_the_numbers_and_bookmarks(app: Application) -> laravel::Result<()> {
    signed_in(&app).await?;

    let user = User::query().first().await?.expect("user");
    let kinds: Vec<_> = user.widgets().into_iter().map(|w| w.kind).collect();
    assert_eq!(
        kinds,
        [
            "search",
            "projects",
            "service_counts",
            "deploys",
            "status",
            "deployments",
            "bookmarks"
        ]
    );
    let widgets = user.widgets();
    assert!(
        widgets
            .iter()
            .enumerate()
            .all(|(i, a)| widgets[i + 1..].iter().all(|b| !a.overlaps(b)))
    );

    Ok(())
}

#[laravel::test]
async fn widgets_snap_to_the_grid_and_stay_on_the_page(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;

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
    let session = unlocked(&app).await?;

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
    let session = unlocked(&app).await?;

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
    assert_eq!(user.widgets(), HomeWidget::defaults(), "still the default layout");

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
async fn a_locked_startpage_shows_the_hubs_real_numbers(app: Application) -> laravel::Result<()> {
    let session = signed_in(&app).await?;
    hub_with_a_failed_deploy().await?;

    app.get("/")
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("unlockedUntil", serde_json::Value::Null)
        .equals("overview.projects", 1)
        .equals("overview.services", 1)
        .equals("overview.running", 0)
        .equals("overview.statuses", json!(["failed"]))
        .equals("overview.deploysPerDay.13", 1)
        .equals("deployments.0.service.name", "Blog")
        .equals("servers.0.host", "203.0.113.7")
        .has("serverTime.at")
        .has("serverTime.offset");

    Ok(())
}

#[laravel::test]
async fn a_failed_deploy_stays_on_the_startpage_until_its_service_got_over_it(app: Application) -> laravel::Result<()> {
    let session = signed_in(&app).await?;
    let project = create!(Project { name: "Lab" }).await?;
    let mut services = Vec::new();
    for name in ["broken", "recovered", "busy"] {
        let service = create!(Service {
            project: &project,
            name,
            app_name: format!("{name}-abc123"),
            compose: "",
        })
        .await?;
        services.push(service);
    }
    let [broken, recovered, busy] = &services[..] else {
        unreachable!()
    };
    let runs = [
        (broken, "failed"),
        (broken, "failed"),
        (recovered, "failed"),
        (recovered, "succeeded"),
    ];
    for (service, status) in runs.into_iter().chain([(busy, "succeeded"); 8]) {
        create!(Deployment {
            service,
            action: "deploy",
            status,
        })
        .await?;
    }

    // The eight newest, then the one failure that nothing made up for, once.
    app.get("/")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .has_count("deployments", 9)
        .equals("deployments.7.service.name", "busy")
        .equals("deployments.8.service.name", "broken")
        .equals("deployments.8.status", "failed");

    Ok(())
}

#[laravel::test]
async fn the_startpage_gets_the_status_of_every_service(app: Application) -> laravel::Result<()> {
    let session = signed_in(&app).await?;
    let project = create!(Project { name: "Lab" }).await?;
    for status in ["updating", "deploying", "stopped"] {
        create!(Service {
            project: &project,
            name: status,
            app_name: format!("{status}-abc123"),
            compose: "",
            status,
        })
        .await?;
    }

    app.get("/")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals("overview.services", 3)
        .equals("overview.running", 0)
        .equals("overview.statuses", json!(["updating", "deploying", "stopped"]));

    Ok(())
}

#[laravel::test]
async fn hidden_widgets_keep_their_data_out_of_a_locked_page(app: Application) -> laravel::Result<()> {
    hub_with_a_failed_deploy().await?;
    let locked = locked_with(
        &app,
        json!([
            { "id": "p", "kind": "projects", "x": 0.0, "y": 0.0, "w": 0.25, "h": 0.25 },
            { "id": "st", "kind": "status", "x": 0.25, "y": 0.0, "w": 0.25, "h": 0.25, "privacy": "hidden" },
            { "id": "d", "kind": "deployments", "x": 0.5, "y": 0.0, "w": 0.5, "h": 0.25, "privacy": "hidden" },
            { "id": "n", "kind": "notes", "x": 0.0, "y": 0.5, "w": 0.25, "h": 0.25, "privacy": "hidden" },
            { "id": "s", "kind": "servers", "x": 0.5, "y": 0.5, "w": 0.5, "h": 0.25, "privacy": "addresses" },
        ]),
    )
    .await?;
    let mut user = User::query().first().await?.expect("user");
    update!(user {
        home_note: Some("Wi-Fi: hunter2".to_owned())
    })
    .await?;

    let page = app.get("/").with_cookies_from(&locked).await.assert_inertia();
    page.equals("overview.projects", 1)
        .equals("overview.services", 1)
        .missing("overview.running")
        .missing("overview.statuses")
        .equals("deployments", serde_json::Value::Null)
        .equals("note", serde_json::Value::Null)
        .equals("noteHidden", true)
        .equals("servers.0.name", "edge")
        .equals("servers.0.host", serde_json::Value::Null);

    let unlocked = app
        .post("/unlock")
        .with_cookies_from(&locked)
        .form([("password", "correct-horse")])
        .await;
    app.get("/")
        .with_cookies_from(&unlocked)
        .await
        .assert_inertia()
        .equals("overview.running", 0)
        .equals("overview.statuses", json!(["failed"]))
        .equals("deployments.0.service.name", "Blog")
        .equals("noteHidden", false)
        .equals("servers.0.host", "203.0.113.7");

    Ok(())
}

#[laravel::test]
async fn a_fully_hidden_servers_widget_sends_no_servers(app: Application) -> laravel::Result<()> {
    hub_with_a_failed_deploy().await?;
    let locked = locked_with(
        &app,
        json!([{ "id": "s", "kind": "servers", "x": 0.0, "y": 0.0, "w": 0.5, "h": 0.25, "privacy": "hidden" }]),
    )
    .await?;

    app.get("/")
        .with_cookies_from(&locked)
        .await
        .assert_inertia()
        .equals("servers", serde_json::Value::Null);

    Ok(())
}

#[laravel::test]
async fn one_visible_widget_still_shows_what_a_hidden_twin_hides(app: Application) -> laravel::Result<()> {
    hub_with_a_failed_deploy().await?;
    let locked = locked_with(
        &app,
        json!([
            { "id": "a", "kind": "servers", "x": 0.0, "y": 0.0, "w": 0.25, "h": 0.25, "privacy": "addresses_always" },
            { "id": "b", "kind": "servers", "x": 0.5, "y": 0.0, "w": 0.25, "h": 0.25 },
        ]),
    )
    .await?;

    app.get("/")
        .with_cookies_from(&locked)
        .await
        .assert_inertia()
        .equals("servers.0.host", "203.0.113.7");

    Ok(())
}

#[laravel::test]
async fn a_hidden_note_cannot_be_written_while_locked(app: Application) -> laravel::Result<()> {
    let locked = locked_with(
        &app,
        json!([{ "id": "n", "kind": "notes", "x": 0.0, "y": 0.0, "w": 0.25, "h": 0.25, "privacy": "hidden" }]),
    )
    .await?;

    app.put("/home/note")
        .with_cookies_from(&locked)
        .form([("note", "overwritten")])
        .await
        .assert_status(403);
    assert_eq!(User::query().first().await?.expect("user").home_note, None);

    Ok(())
}

#[laravel::test]
async fn a_visible_note_still_saves_while_locked(app: Application) -> laravel::Result<()> {
    let session = signed_in(&app).await?;

    app.put("/home/note")
        .with_cookies_from(&session)
        .form([("note", "milk")])
        .await
        .assert_redirect();
    assert_eq!(
        User::query().first().await?.expect("user").home_note.as_deref(),
        Some("milk")
    );

    Ok(())
}

#[laravel::test]
async fn customizing_needs_full_access(app: Application) -> laravel::Result<()> {
    let session = signed_in(&app).await?;

    app.put("/home/widgets")
        .with_cookies_from(&session)
        .json(json!({ "widgets": [{ "kind": "clock", "x": 0.0, "y": 0.0, "w": 0.25, "h": 0.25 }] }))
        .await
        .assert_status(403);
    assert!(User::query().first().await?.expect("user").home_widgets.0.is_empty());

    Ok(())
}

#[laravel::test]
async fn layouts_saved_with_hidden_addresses_keep_them_hidden(app: Application) -> laravel::Result<()> {
    signed_in(&app).await?;
    let mut old = HomeWidget::defaults().remove(0);
    old.kind = "servers".into();
    old.addresses = Some(false);
    let mut user = User::query().first().await?.expect("user");
    update!(user {
        home_widgets: Json(vec![old])
    })
    .await?;

    let widgets = User::query().first().await?.expect("user").widgets();
    assert_eq!(widgets[0].privacy.as_deref(), Some("addresses_always"));
    assert_eq!(widgets[0].addresses, None);

    Ok(())
}

#[laravel::test]
async fn a_kind_can_repeat_and_keeps_its_options(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;

    app.put("/home/widgets")
        .with_cookies_from(&session)
        .json(serde_json::json!({ "widgets": [
            { "id": "panel", "kind": "search", "x": 0.0, "y": 0.0, "w": 0.5, "h": 0.125, "scope": "panel" },
            { "id": "web", "kind": "search", "x": 0.5, "y": 0.0, "w": 0.5, "h": 0.125, "scope": "web", "lock": true, "engine": "brave" },
            { "id": "web", "kind": "clock", "x": 0.0, "y": 0.5, "w": 0.25, "h": 0.25 },
            { "id": "bar", "kind": "bookmarks", "x": 0.0, "y": 0.25, "w": 1.0, "h": 0.125, "style": "minimal", "source": "sites", "background": false, "groups": "separators" },
        ]}))
        .await
        .assert_redirect();

    let user = User::query().first().await?.expect("user");
    let widgets = user.widgets();
    let summary: Vec<_> = widgets
        .iter()
        .map(|w| (w.key(), w.kind.as_str(), w.scope.as_deref(), w.style.as_deref()))
        .collect();
    assert_eq!(
        summary,
        [
            ("panel", "search", Some("panel"), None),
            ("web", "search", Some("web"), None),
            ("bar", "bookmarks", None, Some("minimal")),
        ]
    );
    assert_eq!(widgets[1].lock, Some(true));
    assert_eq!(widgets[1].engine.as_deref(), Some("brave"));
    assert_eq!(widgets[2].source.as_deref(), Some("sites"));
    assert_eq!(widgets[2].background, Some(false));
    assert_eq!(widgets[2].groups.as_deref(), Some("separators"));
    assert_eq!(widgets[0].background, None);

    app.put("/home/widgets")
        .with_cookies_from(&session)
        .json(serde_json::json!({ "widgets": [
            { "id": "a", "kind": "search", "x": 0.0, "y": 0.0, "w": 0.5, "h": 0.125, "scope": "everything" },
        ]}))
        .await
        .assert_status(422);

    Ok(())
}

#[laravel::test]
async fn widgets_keep_their_title_clock_and_server_options(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let first = "0195f1a2-0000-7000-8000-000000000001";

    app.put("/home/widgets")
        .with_cookies_from(&session)
        .json(serde_json::json!({ "widgets": [
            { "id": "c", "kind": "clock", "x": 0.0, "y": 0.0, "w": 0.25, "h": 0.25, "title": false,
              "greeting": "custom", "greetings": "Hi, {first_name}\nWelcome back", "clock": "24", "seconds": true, "date": false },
            { "id": "s", "kind": "servers", "x": 0.5, "y": 0.0, "w": 0.5, "h": 0.5,
              "sort": "custom", "order": [first], "addresses": false },
        ]}))
        .await
        .assert_redirect();

    let widgets = User::query().first().await?.expect("user").widgets();
    assert_eq!(widgets[0].title, Some(false));
    assert_eq!(widgets[0].greeting.as_deref(), Some("custom"));
    assert_eq!(widgets[0].greetings.as_deref(), Some("Hi, {first_name}\nWelcome back"));
    assert_eq!(widgets[0].clock.as_deref(), Some("24"));
    assert_eq!((widgets[0].seconds, widgets[0].date), (Some(true), Some(false)));
    assert_eq!(widgets[1].sort.as_deref(), Some("custom"));
    assert_eq!(widgets[1].order, Some(vec![first.to_owned()]));
    assert_eq!(widgets[1].privacy.as_deref(), Some("addresses_always"));
    assert_eq!(widgets[1].addresses, None);

    for bad in [
        serde_json::json!({ "clock": "13" }),
        serde_json::json!({ "greeting": "loud" }),
        serde_json::json!({ "sort": "random" }),
        serde_json::json!({ "order": ["not-a-uuid"] }),
        serde_json::json!({ "greetings": "x".repeat(1001) }),
    ] {
        let mut widget = serde_json::json!({ "id": "c", "kind": "clock", "x": 0.0, "y": 0.0, "w": 0.25, "h": 0.25 });
        widget.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
        app.put("/home/widgets")
            .with_cookies_from(&session)
            .json(serde_json::json!({ "widgets": [widget] }))
            .await
            .assert_status(422);
    }

    Ok(())
}

#[laravel::test]
async fn the_hubs_own_machine_shows_its_network_address(app: Application) -> laravel::Result<()> {
    let session = signed_in(&app).await?;
    create!(Server {
        name: "alpha",
        host: "host.containers.internal",
        username: "rizzy",
        public_key: "",
        local: true,
        wg_address: Some("10.99.0.1".to_owned()),
        preflight: Some(
            r#"{"hostname":"hub","user":"rizzy","uid":1000,"os_id":"debian","address":"192.168.0.113","checks":[]}"#
                .to_owned()
        ),
    })
    .await?;
    create!(Server {
        name: "beta",
        host: "203.0.113.9",
        username: "podman",
        public_key: "",
    })
    .await?;

    app.get("/")
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("servers.0.host", "192.168.0.113")
        .equals("servers.1.host", "203.0.113.9")
        .has("servers.0.createdAt");

    Ok(())
}

fn with_data_dir() -> Application {
    let dir = std::env::temp_dir().join(format!("rizzy-hub-home-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    app::testing::configure()
        .with_env("HUB_DATA_DIR", dir.to_string_lossy().into_owned())
        .create()
}

#[laravel::test(app = with_data_dir)]
async fn a_search_engines_icon_is_fetched_once_and_kept(app: Application) -> laravel::Result<()> {
    let session = signed_in(&app).await?;
    let http = client::fake()
        .with(
            "www.google.com/*",
            client::response().body(b"\x89PNG\r\n\x1a\nrest of the picture".to_vec()),
        )
        .with(
            "www.bing.com/*",
            client::response().body(b"<svg onload=\"alert(1)\"></svg>".to_vec()),
        )
        .prevent_stray_requests();

    for _ in 0..2 {
        app.get("/search-engines/google/icon")
            .with_cookies_from(&session)
            .await
            .assert_ok()
            .assert_header("content-type", "image/png")
            .assert_header("x-content-type-options", "nosniff");
    }
    // Anything but a bitmap is refused, and the engine isn't asked again straight away.
    for _ in 0..2 {
        app.get("/search-engines/bing/icon")
            .with_cookies_from(&session)
            .await
            .assert_not_found();
    }
    http.assert_sent_count(2);

    app.get("/search-engines/example.com/icon")
        .with_cookies_from(&session)
        .await
        .assert_not_found();
    http.assert_sent_count(2);

    Ok(())
}

fn personal_widgets(privacy: Option<&str>) -> serde_json::Value {
    json!([
        { "id": "b", "kind": "bookmarks", "x": 0.0, "y": 0.0, "w": 0.5, "h": 0.5, "privacy": privacy },
        { "id": "p", "kind": "panels", "x": 0.5, "y": 0.0, "w": 0.5, "h": 0.5, "privacy": privacy },
        { "id": "n", "kind": "notes", "x": 0.0, "y": 0.6, "w": 0.5, "h": 0.4, "privacy": privacy },
    ])
}

/// Sends every change to startpage bookmarks, panels and the note, and answers each status.
async fn change_personal_data(app: &Application, session: &TestResponse) -> laravel::Result<Vec<(String, u16)>> {
    let user = User::query().first().await?.expect("user");
    let kept = create!(Bookmark {
        user: &user,
        title: "Kept",
        url: "https://example.com",
        category: "Work"
    })
    .await?;
    create!(Bookmark {
        user: &user,
        title: "Grouped",
        url: "https://example.org",
        category: "General"
    })
    .await?;
    let panel = create!(Panel {
        user: &user,
        title: "Load",
        url: "https://grafana.example/d/1",
        height: 300
    })
    .await?;

    let bookmark = [("title", "Changed"), ("url", "https://evil.example")];
    let attempts = [
        ("POST /bookmarks", app.post("/bookmarks").form(bookmark)),
        (
            "PUT /bookmarks/{bookmark}",
            app.put(format!("/bookmarks/{}", kept.uuid)).form(bookmark),
        ),
        (
            "PUT /bookmark-groups",
            app.put("/bookmark-groups")
                .form([("name", "General"), ("to", "Renamed")]),
        ),
        (
            "DELETE /bookmark-groups",
            app.delete("/bookmark-groups").form([("name", "Work")]),
        ),
        (
            "DELETE /bookmarks/{bookmark}",
            app.delete(format!("/bookmarks/{}", kept.uuid)),
        ),
        (
            "POST /panels",
            app.post("/panels")
                .form([("title", "Planted"), ("url", "https://evil.example")]),
        ),
        ("DELETE /panels/{panel}", app.delete(format!("/panels/{}", panel.uuid))),
        ("PUT /home/note", app.put("/home/note").form([("note", "overwritten")])),
    ];

    let mut statuses = Vec::new();
    for (name, request) in attempts {
        let response = request.with_cookies_from(session).from("/").await;
        statuses.push((name.to_owned(), response.status().as_u16()));
    }

    Ok(statuses)
}

#[laravel::test]
async fn hidden_personal_data_cannot_be_changed_while_locked(app: Application) -> laravel::Result<()> {
    let locked = locked_with(&app, personal_widgets(Some("hidden"))).await?;

    for (write, status) in change_personal_data(&app, &locked).await? {
        assert_eq!(status, 403, "{write} should be refused");
    }

    let titles: Vec<_> = Bookmark::query()
        .get()
        .await?
        .into_iter()
        .map(|b| (b.title, b.category))
        .collect();
    assert_eq!(
        titles,
        [("Kept".into(), "Work".into()), ("Grouped".into(), "General".into())]
    );
    let panels: Vec<_> = Panel::query().get().await?.into_iter().map(|p| p.title).collect();
    assert_eq!(panels, ["Load"]);
    assert_eq!(User::query().first().await?.expect("user").home_note, None);

    Ok(())
}

#[laravel::test]
async fn visible_personal_data_can_be_changed_while_locked(app: Application) -> laravel::Result<()> {
    let locked = locked_with(&app, personal_widgets(None)).await?;

    for (write, status) in change_personal_data(&app, &locked).await? {
        assert!((300..400).contains(&status), "{write} should go through, got {status}");
    }
    assert_changed().await
}

#[laravel::test]
async fn hidden_personal_data_can_be_changed_once_unlocked(app: Application) -> laravel::Result<()> {
    let session = unlocked_with(&app, personal_widgets(Some("hidden"))).await?;

    for (write, status) in change_personal_data(&app, &session).await? {
        assert!((300..400).contains(&status), "{write} should go through, got {status}");
    }
    assert_changed().await
}

async fn assert_changed() -> laravel::Result<()> {
    let titles: Vec<_> = Bookmark::query()
        .get()
        .await?
        .into_iter()
        .map(|b| (b.title, b.category))
        .collect();
    assert_eq!(
        titles,
        [
            ("Grouped".into(), "Renamed".into()),
            ("Changed".into(), "Renamed".into())
        ]
    );
    let panels: Vec<_> = Panel::query().get().await?.into_iter().map(|p| p.title).collect();
    assert_eq!(panels, ["Planted"]);
    assert_eq!(
        User::query().first().await?.expect("user").home_note.as_deref(),
        Some("overwritten")
    );

    Ok(())
}

#[laravel::test]
async fn a_saved_layout_says_so_and_a_refused_one_asks_to_unlock(app: Application) -> laravel::Result<()> {
    let layout = json!({ "widgets": [{ "kind": "clock", "x": 0.0, "y": 0.0, "w": 0.25, "h": 0.25 }] });
    let session = unlocked(&app).await?;

    let saved = app
        .put("/home/widgets")
        .with_cookies_from(&session)
        .from("/")
        .header("X-Inertia", "true")
        .json(layout.clone())
        .await;
    app.get("/")
        .with_cookies_from(&saved)
        .await
        .assert_inertia()
        .flash("saved", "layout");

    let locked = app.delete("/unlock").with_cookies_from(&saved).await;
    let refused = app
        .put("/home/widgets")
        .with_cookies_from(&locked)
        .from("/")
        .header("X-Inertia", "true")
        .json(layout)
        .await;
    refused.assert_status(303);
    app.get("/")
        .with_cookies_from(&refused)
        .await
        .assert_inertia()
        .missing_flash("saved")
        .satisfies("unlockPrompt", |prompt: String| prompt.contains("Unlock"));

    Ok(())
}

#[laravel::test]
async fn a_service_from_a_public_link_counts_as_from_git(app: Application) -> laravel::Result<()> {
    let session = signed_in(&app).await?;
    let project = create!(Project { name: "Lab" }).await?;
    for (name, repository, git_url) in [
        ("account", Some("egor/blog"), None),
        ("link", None, Some("https://github.com/me/blog")),
        ("hand", None, None),
    ] {
        let is_git = name != "hand";
        create!(Service {
            project: &project,
            name,
            app_name: format!("{name}-abc123"),
            compose: "",
            repository,
            git_url,
            branch: is_git.then_some("main"),
            compose_path: is_git.then_some("compose.yaml"),
        })
        .await?;
    }

    app.get("/")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals("overview.services", 3)
        .equals("overview.fromGit", 2);

    Ok(())
}
