use app::models::{S3Destination, Server, User};
use laravel::http::Method;
use laravel::http::client;
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

const SECRET: &str = "super-secret-key";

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

async fn destination(name: &str, endpoint: &str, priority: i64) -> laravel::Result<S3Destination> {
    create!(S3Destination {
        name,
        endpoint,
        region: "garage",
        bucket: "backups",
        access_key: "GK123",
        secret_key: SECRET,
        path_style: true,
        priority,
    })
    .await
}

fn new_destination(name: &str) -> Vec<(&'static str, String)> {
    vec![
        ("name", name.to_owned()),
        ("endpoint", "https://s3.example.com/".to_owned()),
        ("bucket", "backups".to_owned()),
        ("access_key", "AKIA1".to_owned()),
        ("secret_key", SECRET.to_owned()),
        ("path_style", "1".to_owned()),
    ]
}

#[laravel::test]
async fn destinations_are_added_last_with_the_secret_encrypted(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;

    for name in ["first", "second"] {
        app.post("/s3")
            .with_cookies_from(&session)
            .from("/s3")
            .form(new_destination(name))
            .await
            .assert_redirect_to("/s3");
    }

    let destinations = S3Destination::by_priority().await?;
    assert_eq!(destinations[0].name, "first");
    assert_eq!(destinations[1].priority, destinations[0].priority + 1);
    assert_eq!(destinations[0].endpoint, "https://s3.example.com");
    assert!(destinations[0].path_style);
    assert_eq!(destinations[0].secret_key.as_str(), SECRET);
    app.assert_database_missing("s3_destinations", json!({ "secret_key": SECRET }))
        .await;

    Ok(())
}

#[laravel::test]
async fn a_new_destination_needs_a_secret(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let mut form = new_destination("no-secret");
    form.retain(|(field, _)| *field != "secret_key");

    app.post("/s3")
        .with_cookies_from(&session)
        .from("/s3")
        .form(form)
        .await
        .assert_redirect_back_with_errors(&["secret_key"]);

    Ok(())
}

#[laravel::test]
async fn editing_without_a_secret_keeps_the_stored_one(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let stored = destination("b2", "https://s3.example.com", 0).await?;
    let mut form = new_destination("b2-renamed");
    form.retain(|(field, _)| *field != "secret_key");

    app.put(format!("/s3/{}", stored.uuid))
        .with_cookies_from(&session)
        // Servers list the storage they run too, so the answer is the page it was edited on...
        .from("/servers/nas?tab=s3")
        .form(form)
        .await
        .assert_redirect_to("/servers/nas?tab=s3");

    let updated = S3Destination::find_or_fail(stored.id).await?;
    assert_eq!(updated.name, "b2-renamed");
    assert_eq!(updated.secret_key.as_str(), SECRET);

    Ok(())
}

#[laravel::test]
async fn a_passing_test_writes_and_deletes_a_check_object(app: Application) -> laravel::Result<()> {
    let http = client::fake();
    let session = unlocked(&app).await?;
    let stored = destination("garage", "http://10.0.0.5:3900", 0).await?;

    app.post(format!("/s3/{}/checks", stored.uuid))
        .with_cookies_from(&session)
        .from("/s3")
        .await
        .assert_redirect_to("/s3");

    http.assert_sent(|request| {
        request.method() == Method::PUT
            && request
                .url()
                .starts_with("http://10.0.0.5:3900/backups/.rizzy-hub-check")
    });
    http.assert_sent(|request| request.method() == Method::DELETE);
    assert_eq!(S3Destination::find_or_fail(stored.id).await?.status, "ok");

    Ok(())
}

#[laravel::test]
async fn a_refused_test_keeps_the_reason(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with(
        "s3.example.com/*",
        client::response()
            .status(403)
            .body("<Error><Code>AccessDenied</Code><Message>No write</Message></Error>"),
    );
    let session = unlocked(&app).await?;
    let stored = destination("aws", "https://s3.example.com", 0).await?;

    app.post(format!("/s3/{}/checks", stored.uuid))
        .with_cookies_from(&session)
        .from("/s3")
        .await;

    let checked = S3Destination::find_or_fail(stored.id).await?;
    assert_eq!(checked.status, "failed");
    assert!(checked.status_detail.unwrap().contains("AccessDenied: No write"));

    Ok(())
}

#[laravel::test]
async fn a_destination_moves_to_the_place_it_was_given(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    destination("local", "http://10.0.0.5:3900", 0).await?;
    let remote = destination("remote", "https://s3.example.com", 1).await?;

    app.put(format!("/s3/{}/priority", remote.uuid))
        .with_cookies_from(&session)
        .from("/s3")
        .form([("position", "0")])
        .await
        .assert_redirect_to("/s3");

    let names: Vec<_> = S3Destination::by_priority()
        .await?
        .into_iter()
        .map(|d| d.name)
        .collect();
    assert_eq!(names, ["remote", "local"]);

    Ok(())
}

#[laravel::test]
async fn moving_a_row_of_the_second_page_changes_that_row(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let mut expected = Vec::new();
    for priority in 0..30 {
        let name = format!("s3-{priority:02}");
        destination(&name, "https://s3.example.com", priority).await?;
        expected.push(name);
    }
    // The list shows 25 to a page, so this is the third row of page two...
    let moved = S3Destination::by_priority().await?.remove(27);

    for (position, swapped) in [(26, (26, 27)), (27, (26, 27)), (28, (27, 28))] {
        app.put(format!("/s3/{}/priority", moved.uuid))
            .with_cookies_from(&session)
            .from("/s3?s3.page=2")
            .form([("position", position.to_string())])
            .await
            .assert_redirect_to("/s3?s3.page=2");

        expected.swap(swapped.0, swapped.1);
        let names: Vec<_> = S3Destination::by_priority()
            .await?
            .into_iter()
            .map(|destination| destination.name)
            .collect();
        assert_eq!(names, expected);
    }

    Ok(())
}

#[laravel::test]
async fn a_place_past_the_end_is_the_last_one(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let first = destination("first", "https://s3.example.com", 0).await?;
    destination("second", "https://s3.example.com", 1).await?;

    app.put(format!("/s3/{}/priority", first.uuid))
        .with_cookies_from(&session)
        .from("/s3")
        .form([("position", "99")])
        .await
        .assert_redirect_to("/s3");
    app.put(format!("/s3/{}/priority", first.uuid))
        .with_cookies_from(&session)
        .from("/s3")
        .form([("position", "-1")])
        .await
        .assert_redirect_back_with_errors(&["position"]);

    let names: Vec<_> = S3Destination::by_priority()
        .await?
        .into_iter()
        .map(|destination| destination.name)
        .collect();
    assert_eq!(names, ["second", "first"]);

    Ok(())
}

#[laravel::test]
async fn a_destination_on_a_managed_server_is_flagged(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let server = create!(Server {
        name: "nas",
        host: "10.0.0.5",
        username: "podman",
        public_key: "",
    })
    .await?;
    let mut form = new_destination("nas-s3");
    form[1].1 = "http://10.0.0.5:3900".into();

    app.post("/s3").with_cookies_from(&session).form(form).await;

    let stored = S3Destination::by_priority().await?.remove(0);
    assert_eq!(stored.server_id, Some(server.id));
    app.get("/s3")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .component("S3/Index")
        .satisfies("destinations.0.warning", |warning: String| {
            warning.starts_with("Runs on nas.")
        })
        .satisfies("destinations.0.server.name", |name: String| name == "nas")
        .missing("destinations.0.secret_key")
        .missing("destinations.0.server_id");

    Ok(())
}

#[laravel::test]
async fn a_destination_moved_off_a_server_is_no_longer_said_to_run_there(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let mut server = create!(Server {
        name: "nas",
        host: "10.0.0.5",
        username: "podman",
        public_key: "",
    })
    .await?;
    let form = |endpoint: &str| {
        let mut form = new_destination("nas-s3");
        form[1].1 = endpoint.to_owned();
        form
    };
    app.post("/s3")
        .with_cookies_from(&session)
        .form(form("http://10.0.0.5:3900"))
        .await;
    let stored = S3Destination::by_priority().await?.remove(0);
    let edit = async |endpoint: &str| {
        app.put(format!("/s3/{}", stored.uuid))
            .with_cookies_from(&session)
            .from("/s3")
            .form(form(endpoint))
            .await
            .assert_redirect_to("/s3");
        S3Destination::find_or_fail(stored.id)
            .await
            .map(|edited| edited.server_id)
    };

    // The server goes by another address now, which says nothing about where the storage is...
    update!(server {
        host: "nas.example.test"
    })
    .await?;
    assert_eq!(edit("http://10.0.0.5:3901").await?, Some(server.id));
    assert_eq!(edit("https://s3.eu-central-003.backblazeb2.com").await?, None);

    app.get("/s3")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .satisfies("destinations.0.server", |server: Option<serde_json::Value>| {
            server.is_none()
        })
        .satisfies("destinations.0.warning", |warning: Option<String>| warning.is_none());

    Ok(())
}

#[laravel::test]
async fn a_refused_bucket_or_endpoint_says_what_to_type(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let mut form = new_destination("b2");
    form[1].1 = "s3.example.com".into();
    form[2].1 = "My Bucket".into();

    app.post("/s3")
        .with_cookies_from(&session)
        .from("/s3")
        .form(form)
        .await
        .assert_invalid_messages(&[
            ("endpoint", "Enter the whole address, like https://s3.example.com"),
            ("bucket", "lowercase letters, digits, dots and dashes, like my-backups"),
        ]);

    Ok(())
}

#[laravel::test]
async fn an_install_refuses_names_that_could_escape_the_script(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let server = create!(Server {
        name: "nas",
        host: "10.0.0.5",
        username: "podman",
        public_key: "",
    })
    .await?;

    app.post("/apps/garage/installs")
        .with_cookies_from(&session)
        .from("/apps/garage")
        .form([
            ("server", server.uuid.to_string().as_str()),
            ("name", "../x"),
            ("port", "80"),
            ("bucket", "b'; rm"),
        ])
        .await
        .assert_redirect_back_with_errors(&["name", "port", "bucket"]);

    Ok(())
}
