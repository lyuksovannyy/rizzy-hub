use app::models::{Database, DatabaseBackup, Project, S3Destination, Server, User};
use app::support::database_backups;
use laravel::http::Method;
use laravel::http::client;
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::tz::TimeZone;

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

async fn database(name: &str, status: &str, service_id: Option<u64>) -> laravel::Result<Database> {
    let project = create!(Project { name: "Lab" }).await?;
    let mut database = create!(Database {
        project: &project,
        server_id: None,
        service_id,
        name,
        engine: "postgres",
        version: Some("18".to_owned()),
        container: format!("{name}-db-abc123"),
        port: 0,
        database_name: Some("main".to_owned()),
        username: Some("main".to_owned()),
        password: Some("0123456789abcdef0123".to_owned()),
        root_password: Some("fedcba98765432100123".to_owned()),
        log: None,
        runner: None,
    })
    .await?;
    update!(database { status }).await?;

    Ok(database)
}

async fn destination(name: &str, endpoint: &str, priority: i64) -> laravel::Result<S3Destination> {
    create!(S3Destination {
        name,
        endpoint,
        region: "garage",
        bucket: "backups",
        access_key: "GK123",
        secret_key: "secret",
        path_style: true,
        priority,
    })
    .await
}

async fn finished(database: &Database, status: &str) -> laravel::Result<DatabaseBackup> {
    let mut backup = database_backups::create(database, "schedule").await?;
    update!(backup { status }).await?;

    Ok(backup)
}

#[laravel::test]
async fn running_managed_databases_are_due_once_a_night(app: Application) -> laravel::Result<()> {
    let utc = TimeZone::UTC;
    app.travel_to("2026-12-13T03:10:00Z".parse::<Timestamp>().unwrap());
    let managed = database("main", "running", None).await?;
    database("stopped", "failed", None).await?;

    let ids: Vec<u64> = database_backups::due(&utc).await?.iter().map(|d| d.id).collect();
    assert_eq!(ids, vec![managed.id]);

    let backup = finished(&managed, "succeeded").await?;
    assert!(backup.key.starts_with("rizzy-hub/databases/main-db-abc123/"));
    assert!(backup.key.ends_with(".sql"));
    assert!(database_backups::due(&utc).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn old_dumps_are_deleted_from_every_destination(_app: Application) -> laravel::Result<()> {
    let http = client::fake();
    let mut main = database("main", "running", None).await?;
    update!(main { backup_keep: 1 }).await?;
    destination("local", "http://10.213.7.2:3900", 0).await?;
    destination("remote", "https://s3.example.com", 1).await?;

    let old = finished(&main, "succeeded").await?;
    let kept = finished(&main, "succeeded").await?;
    database_backups::prune(&main).await?;

    let left: Vec<u64> = DatabaseBackup::query().get().await?.iter().map(|b| b.id).collect();
    assert_eq!(left, vec![kept.id]);
    for host in ["10.213.7.2:3900", "s3.example.com"] {
        http.assert_sent(|request| {
            request.method() == Method::DELETE && request.url().contains(host) && request.url().contains(&old.key)
        });
    }

    Ok(())
}

#[laravel::test]
async fn the_database_page_takes_a_schedule_and_lists_backups(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let main = database("main", "running", None).await?;
    finished(&main, "succeeded").await?;
    let path = format!("/databases/{}", main.uuid);

    app.put(format!("{path}/backup-schedule"))
        .with_cookies_from(&session)
        .from(&path)
        .form([("schedule", "weekly"), ("keep", "3"), ("hour", "4")])
        .await
        .assert_redirect_to(&path);
    let saved = Database::find_or_fail(main.id).await?;
    assert_eq!(
        (saved.backup_schedule.as_str(), saved.backup_keep, saved.backup_hour),
        ("weekly", 3, 4)
    );

    app.get(&path)
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Databases/Show")
        .has_count("backups.rows", 1)
        .equals("backups.rows.0.status", "succeeded")
        .has_count("destinations", 0);

    Ok(())
}

#[laravel::test]
async fn backing_up_needs_a_destination_and_a_managed_database(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let main = database("main", "running", None).await?;

    app.post(format!("/databases/{}/backups", main.uuid))
        .with_cookies_from(&session)
        .from(&format!("/databases/{}", main.uuid))
        .await
        .assert_redirect();

    app.assert_database_count("database_backups", 0).await;

    Ok(())
}

#[laravel::test]
async fn an_unfinished_dump_is_not_restored(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let main = database("main", "running", None).await?;
    let backup = finished(&main, "failed").await?;

    app.post(format!("/database-backups/{}/restores", backup.uuid))
        .with_cookies_from(&session)
        .from(&format!("/databases/{}", main.uuid))
        .await
        .assert_redirect();

    assert_eq!(Database::find_or_fail(main.id).await?.status, "running");

    Ok(())
}

#[laravel::test]
async fn a_replaced_server_offers_to_restore_its_databases_too(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let server = create!(Server {
        name: "oracle",
        host: "203.0.113.9",
        username: "podman",
        public_key: "ssh-ed25519 AAAA rizzy-hub",
    })
    .await?;
    let mut main = database("main", "running", None).await?;
    update!(main {
        server_id: Some(server.id)
    })
    .await?;
    let mut never_backed_up = database("scratch", "running", None).await?;
    update!(never_backed_up {
        server_id: Some(server.id)
    })
    .await?;
    finished(&main, "succeeded").await?;

    app.get(format!("/servers/{}", server.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("restorable", json!(["main"]));

    Ok(())
}

#[laravel::test]
async fn a_dump_that_missed_a_destination_is_partial(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let main = database("main", "running", None).await?;
    let mut whole = finished(&main, "succeeded").await?;
    update!(whole {
        stored_on: Some("near\nfar away".to_owned())
    })
    .await?;
    let mut partial = finished(&main, "succeeded").await?;
    update!(partial {
        stored_on: Some("near".to_owned()),
        missed: Some("far away has no copy (timed out)".to_owned()),
    })
    .await?;

    // Another database's dumps are never offered here...
    let other = database("other", "running", None).await?;
    finished(&other, "succeeded").await?;

    for (query, expected) in [
        ("f.status=partial", vec![&partial]),
        ("f.status=succeeded", vec![&whole]),
        ("sort=-created", vec![&partial, &whole]),
        ("f.destinations=near", vec![&partial, &whole]),
        ("f.destinations=far+away", vec![&whole]),
        // A name inside another one is not that destination...
        ("f.destinations=far", vec![]),
        ("q=far", vec![&partial, &whole]),
        ("q=timed+out", vec![&partial]),
    ] {
        let expected: Vec<String> = expected.iter().map(|backup| backup.uuid.to_string()).collect();
        app.get(format!("/databases/{}?database-backups.{query}", main.uuid))
            .with_cookies_from(&session)
            .await
            .assert_ok()
            .assert_inertia()
            .satisfies("backups.rows", |rows: Vec<serde_json::Value>| {
                let uuids: Vec<_> = rows.iter().map(|row| row["uuid"].as_str().unwrap()).collect();
                assert_eq!(uuids, expected, "{query}");
                true
            });
    }

    app.get(format!("/database-backups/{}/log", partial.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_json_path("log", "");

    Ok(())
}
