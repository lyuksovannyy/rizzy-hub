use app::models::{Backup, BackupCopy, Deployment, Project, S3Destination, Server, Service, User};
use app::support::backup_compare::Level;
use app::support::s3::{Bucket, PART_SIZE};
use app::support::{backup_downloads, backups, restores};
use laravel::http::Method;
use laravel::http::client::{self, Request};
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::tz::TimeZone;

const COMPOSE: &str = "services:\n  db:\n    image: docker.io/library/mariadb:11\n    volumes: ['data:/var/lib/mysql', '/srv/certs:/certs']\nvolumes:\n  data:\n";
const NO_VOLUMES: &str = "services:\n  web:\n    image: docker.io/library/nginx:1.27\n";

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

async fn service(compose: &str, status: &str) -> laravel::Result<Service> {
    let project = create!(Project { name: "Lab" }).await?;

    create!(Service {
        project: &project,
        server_id: None,
        name: "Wiki",
        app_name: Service::app_name_for("Wiki"),
        compose,
        status,
        backup_enabled: true,
    })
    .await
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

async fn finished_backup(service: &Service, status: &str) -> laravel::Result<Backup> {
    let mut backup = backups::create(service, "schedule").await?;
    update!(backup {
        status,
        volumes: Some("wiki-abc123_data".to_owned()),
        dumps: Some("main.sql".to_owned()),
    })
    .await?;
    update!(BackupCopy::query().filter(BackupCopy::backup_id.eq(backup.id)) { status }).await?;

    Ok(backup)
}

#[laravel::test]
async fn backing_up_needs_an_s3_destination(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let service = service(COMPOSE, "running").await?;

    app.post(format!("/services/{}/backups", service.uuid))
        .with_cookies_from(&session)
        .from(&format!("/services/{}", service.uuid))
        .await
        .assert_redirect();

    app.assert_database_count("backups", 0).await;

    Ok(())
}

#[laravel::test]
async fn a_backup_gets_one_copy_per_destination_in_priority_order(_app: Application) -> laravel::Result<()> {
    let service = service(COMPOSE, "running").await?;
    let slow = destination("remote", "https://s3.example.com", 5).await?;
    let local = destination("local", "http://10.213.7.2:3900", 0).await?;

    let backup = backups::create(&service, "manual").await?;

    assert!(backup.prefix.starts_with(&format!("rizzy-hub/{}/", service.app_name)));
    let copies = BackupCopy::query()
        .filter(BackupCopy::backup_id.eq(backup.id))
        .order_by(BackupCopy::id.asc())
        .get()
        .await?;
    let order: Vec<u64> = copies.iter().map(|c| c.s3_destination_id).collect();
    assert_eq!(order, vec![local.id, slow.id]);

    Ok(())
}

fn at(time: &str) -> Timestamp {
    time.parse().unwrap()
}

#[laravel::test]
async fn only_running_services_with_volumes_that_opted_in_are_due_once_a_night(
    app: Application,
) -> laravel::Result<()> {
    let utc = TimeZone::UTC;
    app.travel_to(at("2026-12-13T03:30:00Z"));
    let due = service(COMPOSE, "running").await?;
    let mut off = service(COMPOSE, "running").await?;
    update!(off { backup_enabled: false }).await?;
    service(NO_VOLUMES, "running").await?;
    service(COMPOSE, "stopped").await?;

    let ids: Vec<u64> = backups::due(&utc).await?.iter().map(|s| s.id).collect();
    assert_eq!(ids, vec![due.id]);

    finished_backup(&due, "failed").await?;
    assert!(backups::due(&utc).await?.is_empty());

    app.travel_to(at("2026-12-14T12:00:00Z"));
    assert!(backups::due(&utc).await?.is_empty(), "never in the middle of the day");

    app.travel_to(at("2026-12-15T03:05:00Z"));
    assert_eq!(backups::due(&utc).await?.len(), 1);

    Ok(())
}

#[laravel::test]
async fn the_nightly_window_follows_the_hour_and_the_timezone(_app: Application) -> laravel::Result<()> {
    let berlin = TimeZone::get("Europe/Berlin").unwrap();
    let now = |time: &str| at(time).to_zoned_datetime(TimeZone::UTC);

    // 03:00 in Berlin is 02:00 UTC in winter...
    assert!(backups::is_due("daily", 3, None, &now("2026-12-13T02:10:00Z"), &berlin));
    assert!(!backups::is_due(
        "daily",
        3,
        None,
        &now("2026-12-13T01:50:00Z"),
        &berlin
    ));
    assert!(!backups::is_due(
        "daily",
        3,
        None,
        &now("2026-12-13T06:00:00Z"),
        &berlin
    ));
    assert!(backups::is_due(
        "daily",
        23,
        None,
        &now("2026-12-13T00:30:00Z"),
        &berlin
    ));

    let last_night = Some(at("2026-12-12T02:15:00Z"));
    assert!(backups::is_due(
        "daily",
        3,
        last_night,
        &now("2026-12-13T02:10:00Z"),
        &berlin
    ));
    assert!(!backups::is_due(
        "weekly",
        3,
        last_night,
        &now("2026-12-13T02:10:00Z"),
        &berlin
    ));
    assert!(backups::is_due(
        "weekly",
        3,
        last_night,
        &now("2026-12-19T02:10:00Z"),
        &berlin
    ));
    assert!(!backups::is_due("off", 3, None, &now("2026-12-13T02:10:00Z"), &berlin));

    Ok(())
}

#[laravel::test]
async fn old_backups_are_deleted_from_every_destination(_app: Application) -> laravel::Result<()> {
    let http = client::fake();
    let mut service = service(COMPOSE, "running").await?;
    update!(service {
        backup_inherits: false,
        backup_keep: 2
    })
    .await?;
    destination("local", "http://10.213.7.2:3900", 0).await?;
    destination("remote", "https://s3.example.com", 1).await?;

    let oldest = finished_backup(&service, "succeeded").await?;
    let failed = finished_backup(&service, "failed").await?;
    let kept = [
        finished_backup(&service, "succeeded").await?,
        finished_backup(&service, "succeeded").await?,
    ];

    backups::prune(&service).await?;

    let left: Vec<u64> = Backup::query().get().await?.iter().map(|b| b.id).collect();
    assert_eq!(left, vec![kept[0].id, kept[1].id]);
    for host in ["10.213.7.2:3900", "s3.example.com"] {
        for key in [oldest.key("wiki-abc123_data"), oldest.dump_key("main.sql")] {
            http.assert_sent(|request| {
                request.method() == Method::DELETE && request.url().contains(host) && request.url().contains(&key)
            });
        }
    }
    assert!(failed.id < kept[0].id);

    Ok(())
}

#[laravel::test]
async fn an_unreachable_destination_keeps_the_backup_for_the_next_prune(_app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("s3.example.com/*", client::failed_connection());
    let mut service = service(COMPOSE, "running").await?;
    update!(service {
        backup_inherits: false,
        backup_keep: 1
    })
    .await?;
    destination("remote", "https://s3.example.com", 0).await?;

    let old = finished_backup(&service, "succeeded").await?;
    finished_backup(&service, "succeeded").await?;

    backups::prune(&service).await?;

    assert!(Backup::find(old.id).await?.is_some());

    Ok(())
}

#[laravel::test]
async fn large_archives_are_uploaded_in_parts(_app: Application) -> laravel::Result<()> {
    let http = client::fake().with("10.213.7.2:3900/*", |request: &Request| {
        let url = request.url();
        if *request.method() == Method::POST && url.contains("uploads") {
            client::response().body(
                "<InitiateMultipartUploadResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><Bucket>backups</Bucket><Key>a</Key><UploadId>up-1</UploadId></InitiateMultipartUploadResult>",
            )
        } else if *request.method() == Method::PUT {
            client::response().header("etag", "\"part\"")
        } else {
            client::response().body("<CompleteMultipartUploadResult><ETag>\"all\"</ETag></CompleteMultipartUploadResult>")
        }
    });
    let dir = std::env::temp_dir().join(format!("rizzy-upload-{}", std::process::id()));
    tokio::fs::create_dir_all(&dir).await?;
    let path = dir.join("big.tar.gz");
    tokio::fs::write(&path, vec![1u8; PART_SIZE + 10]).await?;

    let bucket = Bucket::new("http://10.213.7.2:3900", true, "backups", "garage", "GK1", "secret").unwrap();
    let size = bucket.upload("a", &path).await.unwrap();
    tokio::fs::remove_dir_all(&dir).await?;

    assert_eq!(size, PART_SIZE as u64 + 10);
    let parts = http
        .sent()
        .iter()
        .filter(|request| *request.method() == Method::PUT)
        .map(|request| request.body().len())
        .collect::<Vec<_>>();
    assert_eq!(parts, vec![PART_SIZE, 10]);
    http.assert_sent(|request| {
        *request.method() == Method::POST
            && request.url().contains("uploadId=up-1")
            && String::from_utf8_lossy(request.body()).contains("<PartNumber>2</PartNumber>")
    });

    Ok(())
}

#[laravel::test]
async fn an_unfinished_backup_is_not_restored(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let service = service(COMPOSE, "running").await?;
    let backup = finished_backup(&service, "failed").await?;

    app.post(format!("/backups/{}/restores", backup.uuid))
        .with_cookies_from(&session)
        .from(&format!("/services/{}", service.uuid))
        .form([("server", "local")])
        .await
        .assert_redirect();

    app.assert_database_count("deployments", 0).await;

    Ok(())
}

#[laravel::test]
async fn the_service_page_lists_backups_and_the_server_page_offers_a_restore(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let server = create!(Server {
        name: "oracle",
        host: "203.0.113.9",
        username: "podman",
        public_key: "ssh-ed25519 AAAA rizzy-hub",
    })
    .await?;
    let mut service = service(COMPOSE, "running").await?;
    update!(service {
        server_id: Some(server.id)
    })
    .await?;
    destination("local", "http://10.213.7.2:3900", 0).await?;
    finished_backup(&service, "succeeded").await?;

    app.get(format!("/services/{}", service.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Services/Show")
        .has_count("backups.rows", 1)
        .equals("destinations", json!(["local"]))
        .equals("backups.rows.0.copies.0.destination", "local");

    app.get(format!("/servers/{}", server.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("restorable", json!(["Wiki"]));

    Ok(())
}

#[laravel::test]
async fn a_destination_that_took_nothing_is_on_record(_app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("s3.example.com/*", client::failed_connection());
    destination("near", "http://10.213.7.2:3900", 0).await?;
    destination("far", "https://s3.example.com", 1).await?;
    let dump = std::env::temp_dir().join(format!("rizzy-dump-{}.sql", laravel::str::random(6)));
    tokio::fs::write(&dump, "select 1;").await?;

    let files = [("main.sql".to_owned(), dump.clone())];
    let stored = backups::store(&files, &mut String::new(), &S3Destination::query()).await;
    tokio::fs::remove_file(&dump).await?;

    let stored = stored.map_err(laravel::Error::msg)?;
    assert_eq!(stored.on, ["near"]);
    let missed = stored.missed().expect("the far one is named");
    assert_eq!(missed.lines().count(), 1);
    assert!(missed.contains("far"), "{missed}");

    Ok(())
}

/// Waits for a restore and for the deploy that follows it.
async fn all_deployed(service: &Service) -> laravel::Result<()> {
    for _ in 0..240 {
        let deployments = Deployment::query()
            .filter(Deployment::service_id.eq(service.id))
            .get()
            .await?;
        if let Some(failed) = deployments.iter().find(|deployment| deployment.status == "failed") {
            panic!("{:?}", failed.log);
        }
        if deployments.len() == 2 && deployments.iter().all(|deployment| deployment.status == "succeeded") {
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    panic!("it was not deployed");
}

/// A whole backup and restore against a real S3 server and the local `podman`. Set
/// `RIZZY_E2E_S3="http://127.0.0.1:3900 <access key> <secret key>"` (a bucket named `backups`)
/// and run `cargo test --test backups -- --ignored`.
#[laravel::test(app = app::testing::with_real_podman)]
#[ignore = "needs Podman and a real S3 server"]
async fn a_real_backup_restores_the_volume_as_it_was(app: Application) -> laravel::Result<()> {
    let settings = std::env::var("RIZZY_E2E_S3").expect("RIZZY_E2E_S3 is set");
    let [endpoint, access_key, secret_key]: [&str; 3] =
        settings.split_whitespace().collect::<Vec<_>>().try_into().unwrap();
    create!(S3Destination {
        name: "garage",
        endpoint,
        region: "garage",
        bucket: "backups",
        access_key,
        secret_key,
        path_style: true,
    })
    .await?;
    let compose = "services:\n  app:\n    image: docker.io/library/alpine:3\n    command: ['sleep', '600']\n    volumes: ['data:/data']\nvolumes:\n  data:\n";
    let service = service(compose, "running").await?;
    let containers = hub_ops::Containers::local();
    let stack = service.stack().unwrap();
    let container = stack.container_name("app");
    // Not through a deploy: it would pull, and a registry's rate limit isn't what this test is about...
    let volume = format!("{}:/data", stack.backed_up_volumes()[0]);
    let stack_label = format!("{}={}", hub_ops::compose::STACK_LABEL, stack.name);
    containers
        .step(&hub_ops::Step {
            title: "app".into(),
            args: [
                "run",
                "--detach",
                "--name",
                &container,
                "--label",
                &stack_label,
                "--volume",
                &volume,
                "docker.io/library/alpine:3",
                "sleep",
                "600",
            ]
            .map(String::from)
            .to_vec(),
            timeout: std::time::Duration::from_secs(120),
            may_fail: false,
            wait: None,
            env: Vec::new(),
        })
        .await
        .unwrap();
    let exec = |script: &'static str| {
        let step = hub_ops::Step {
            title: script.into(),
            args: ["exec", &container, "sh", "-c", script].map(String::from).to_vec(),
            timeout: std::time::Duration::from_secs(120),
            may_fail: false,
            wait: None,
            env: Vec::new(),
        };
        let containers = containers.clone();
        async move { containers.step(&step).await.unwrap() }
    };
    exec("head -c 40000000 /dev/urandom > /data/big && echo original > /data/note").await;
    let checksum = exec("md5sum /data/big").await;
    let hub = app::config::hub::Hub {
        data_dir: std::env::temp_dir().join("rizzy-e2e").display().to_string(),
        ..app.config().section::<app::config::hub::Hub>().clone()
    };

    let backup = backups::create(&service, "manual").await?;
    backups::run(backup.id, hub.clone()).await?;
    let backup = Backup::find_or_fail(backup.id).await?;
    assert_eq!(backup.status, "succeeded", "{:?}", backup.log);
    assert!(backup.size_bytes > 40_000_000);

    exec("echo changed > /data/note && rm /data/big").await;
    restores::restore(&backup, None, Level::Slight, hub.clone()).await?;
    all_deployed(&service).await?;

    let read = |volume: String, script: &'static str| {
        let step = hub_ops::Step {
            title: script.into(),
            args: [
                "run",
                "--rm",
                "--pull",
                "never",
                "-v",
                &volume,
                "docker.io/library/alpine:3",
                "sh",
                "-c",
                script,
            ]
            .map(String::from)
            .to_vec(),
            timeout: std::time::Duration::from_secs(120),
            may_fail: false,
            wait: None,
            env: Vec::new(),
        };
        let containers = containers.clone();
        async move { containers.step(&step).await.unwrap() }
    };
    assert_eq!(read(volume.clone(), "cat /data/note").await.trim(), "original");
    assert_eq!(
        read(volume.clone(), "md5sum /data/big").await.split_whitespace().next(),
        checksum.split_whitespace().next()
    );

    // The same backup taken out of the hub and brought to another service...
    let session = unlocked(&app).await?;
    let outgoing = backup_downloads::whole(&backup, &service.app_name, &TimeZone::UTC)
        .await?
        .expect("the storage has it");
    let mut answer = outgoing.into_response();
    let file = axum::body::to_bytes(std::mem::take(answer.body_mut()), usize::MAX)
        .await
        .unwrap();
    let other = self::service(compose, "new").await?;
    let begun = app
        .post(format!("/services/{}/backup-uploads", other.uuid))
        .with_cookies_from(&session)
        .json(json!({ "size": file.len() }))
        .await;
    let begun: serde_json::Value = serde_json::from_str(&begun.text())?;
    let upload = format!("/backup-uploads/{}", begun["upload"].as_str().unwrap());
    let part = begun["part"].as_u64().unwrap() as usize;
    for (at, bytes) in file.chunks(part).enumerate() {
        app.put(format!("{upload}/parts?offset={}", at * part))
            .with_cookies_from(&session)
            .header("content-type", "application/octet-stream")
            .body(bytes.to_vec())
            .await
            .assert_ok();
    }
    app.post(format!("{upload}/completions"))
        .with_cookies_from(&session)
        .json(json!({ "accepts": "slight" }))
        .await;
    let mut uploaded = None;
    for _ in 0..240 {
        uploaded = Backup::query()
            .filter(Backup::service_id.eq(other.id))
            .filter(Backup::status.eq("succeeded"))
            .first()
            .await?;
        if uploaded.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    restores::restore(&uploaded.expect("it was stored"), None, Level::Slight, hub).await?;
    all_deployed(&other).await?;
    let other_stack = other.stack().unwrap();
    let copied = read(
        format!("{}:/data", other_stack.backed_up_volumes()[0]),
        "md5sum /data/big",
    )
    .await;
    assert_eq!(copied.split_whitespace().next(), checksum.split_whitespace().next());

    for (service, stack) in [(&service, &stack), (&other, &other_stack)] {
        for step in hub_ops::compose::remove_steps(
            &service.app_name,
            &[stack.container_name("app")],
            &stack.backed_up_volumes(),
        ) {
            let _ = containers.step(&step).await;
        }
    }

    Ok(())
}

#[laravel::test]
async fn a_backup_missing_a_copy_is_partial(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let service = service(COMPOSE, "running").await?;
    let near = destination("near", "http://10.213.7.2:3900", 0).await?;
    destination("far", "https://s3.example.com", 1).await?;
    let whole = finished_backup(&service, "succeeded").await?;
    let partial = finished_backup(&service, "succeeded").await?;
    let failed = finished_backup(&service, "failed").await?;
    let copies = BackupCopy::query().filter(
        BackupCopy::backup_id.eq(failed.id)
            | (BackupCopy::backup_id.eq(partial.id) & BackupCopy::s3_destination_id.ne(near.id)),
    );
    update!(copies {
        status: "failed",
        detail: Some("no route to host".to_owned()),
    })
    .await?;
    let reason = Backup::query().filter(Backup::id.eq(failed.id));
    update!(reason {
        log: Some("▸ Archive\n\n✗ No space left on device\n".to_owned())
    })
    .await?;
    // Another service's backups are never offered here...
    let other = self::service(COMPOSE, "running").await?;
    finished_backup(&other, "succeeded").await?;

    for (filter, expected) in [
        ("f.status=partial", vec![&partial]),
        ("f.status=succeeded", vec![&whole]),
        ("f.status=succeeded,failed", vec![&failed, &whole]),
        ("f.destinations=near", vec![&partial, &whole]),
        ("f.destinations=far", vec![&whole]),
        ("f.destinations=gone", vec![]),
        ("f.trigger=manual", vec![]),
        ("q=space+left", vec![&failed]),
        ("q=no+route", vec![&failed, &partial]),
        ("q=FAR", vec![&failed, &partial, &whole]),
        ("q=archive+far", vec![&failed]),
        ("q=nowhere", vec![]),
    ] {
        let expected: Vec<String> = expected.iter().map(|backup| backup.uuid.to_string()).collect();
        app.get(format!("/services/{}?service-backups.{filter}", service.uuid))
            .with_cookies_from(&session)
            .await
            .assert_ok()
            .assert_inertia()
            .satisfies("backups.rows", |rows: Vec<serde_json::Value>| {
                let uuids: Vec<_> = rows.iter().map(|row| row["uuid"].as_str().unwrap()).collect();
                assert_eq!(uuids, expected, "{filter}");
                true
            });
    }

    app.get(format!("/services/{}", service.uuid))
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals("backups.total", 3)
        .equals("backups.rows.1.status", "partial")
        .missing("backups.rows.1.log");
    app.get(format!("/backups/{}/log", partial.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_json_path("status", "succeeded");

    Ok(())
}
