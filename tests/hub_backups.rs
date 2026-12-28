use app::config::hub::Hub;
use app::models::{HubBackup, RecoveryKey, S3Destination, User};
use app::support::hub_backups::{self, LATEST};
use hub_ops::bundle;
use laravel::http::Method;
use laravel::http::client;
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

async fn destination() -> laravel::Result<S3Destination> {
    create!(S3Destination {
        name: "garage",
        endpoint: "http://10.213.7.2:3900",
        region: "garage",
        bucket: "backups",
        access_key: "GK123",
        secret_key: "secret",
        path_style: true,
    })
    .await
}

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("rizzy-hub-test-{name}-{}", laravel::str::random(6)));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[laravel::test]
async fn the_recovery_key_is_shown_once_and_only_its_public_half_is_kept(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;

    app.post("/backups/recovery-key")
        .with_cookies_from(&session)
        .from("/backups")
        .await
        .assert_redirect_to("/backups");

    let key = RecoveryKey::current().await?.expect("a key was made");
    assert!(key.recipient.starts_with("age1"));
    assert!(bundle::is_valid_recipient(&key.recipient));

    app.get("/backups")
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Backups/Index")
        .equals("recovery_key.recipient", key.recipient.as_str())
        .equals("destinations", json!([]));

    Ok(())
}

#[laravel::test]
async fn the_hub_does_not_back_itself_up_without_a_recovery_key(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    destination().await?;

    app.post("/backups")
        .with_cookies_from(&session)
        .from("/backups")
        .await
        .assert_redirect();

    app.assert_database_count("hub_backups", 0).await;
    assert!(!hub_backups::is_ready().await?);

    Ok(())
}

#[laravel::test]
async fn a_hub_backup_that_was_given_up_uploads_nothing(app: Application) -> laravel::Result<()> {
    let http = client::fake();
    destination().await?;
    let key = bundle::generate_recovery_key();
    create!(RecoveryKey {
        recipient: &key.recipient
    })
    .await?;
    let data_dir = scratch("given-up-data");
    std::fs::create_dir_all(&data_dir).unwrap();
    let hub = Hub {
        data_dir: data_dir.display().to_string(),
        ..app.config().section::<Hub>().clone()
    };
    let workdir = scratch("given-up-work");
    std::fs::create_dir_all(workdir.join("stage")).unwrap();
    std::fs::write(workdir.join("stage/database.sqlite"), "sqlite bytes").unwrap();

    let backup = hub_backups::create("schedule").await?;
    assert!(hub_backups::give_up(HubBackup::find_or_fail(backup.id).await?).await?);
    let outcome = hub_backups::seal_and_store(&backup, &hub, &workdir, "database.sqlite", &mut String::new()).await;

    assert!(outcome.is_err());
    assert!(http.sent().is_empty(), "`latest` still names the backup before it");

    let _ = std::fs::remove_dir_all(data_dir);
    let _ = std::fs::remove_dir_all(workdir);
    Ok(())
}

#[laravel::test]
async fn a_hub_bundle_holds_the_database_keys_and_app_key_and_opens_with_the_recovery_key(
    app: Application,
) -> laravel::Result<()> {
    let http = client::fake();
    destination().await?;
    let key = bundle::generate_recovery_key();
    create!(RecoveryKey {
        recipient: &key.recipient
    })
    .await?;
    let data_dir = scratch("data");
    std::fs::create_dir_all(data_dir.join("ssh")).unwrap();
    std::fs::write(data_dir.join("ssh/server-1"), "ssh private key").unwrap();
    std::fs::create_dir_all(data_dir.join("backups/old")).unwrap();
    std::fs::write(data_dir.join("backups/old/junk"), "scratch").unwrap();
    std::fs::create_dir_all(data_dir.join("builds/wiki-1")).unwrap();
    std::fs::write(data_dir.join("builds/wiki-1/source.tar.gz"), "scratch").unwrap();
    let hub = Hub {
        data_dir: data_dir.display().to_string(),
        ..app.config().section::<Hub>().clone()
    };
    let workdir = scratch("work");
    std::fs::create_dir_all(workdir.join("stage")).unwrap();
    std::fs::write(workdir.join("stage/database.sqlite"), "sqlite bytes").unwrap();

    let backup = hub_backups::create("manual").await?;
    let mut log = String::new();
    hub_backups::seal_and_store(&backup, &hub, &workdir, "database.sqlite", &mut log)
        .await
        .unwrap();

    let saved = HubBackup::find_or_fail(backup.id).await?;
    assert_eq!(saved.stored_on.as_deref(), Some("garage"));
    let sent = http.sent();
    let upload = sent
        .iter()
        .find(|r| *r.method() == Method::PUT && r.url().contains(&backup.key))
        .expect("the bundle was uploaded");
    let pointer = sent
        .iter()
        .find(|r| *r.method() == Method::PUT && r.url().contains(LATEST))
        .expect("latest was updated");
    assert_eq!(pointer.body(), backup.key.as_bytes());

    let sealed = workdir.join("downloaded.age");
    std::fs::write(&sealed, upload.body()).unwrap();
    let opened = workdir.join("opened");
    bundle::open(&sealed, &key.secret, &opened).unwrap();
    assert_eq!(
        hub_backups::app_key(&opened).unwrap(),
        app.config().app.key.clone().unwrap()
    );
    assert_eq!(bundle::read_entry(&opened, "database.sqlite").unwrap(), "sqlite bytes");
    assert!(
        bundle::read_entry(&opened, "manifest.json")
            .unwrap()
            .contains("\"sqlite\"")
    );

    let new_data_dir = scratch("restored");
    assert_eq!(hub_backups::restore_data_dir(&opened, &new_data_dir).unwrap(), 1);
    assert_eq!(
        std::fs::read_to_string(new_data_dir.join("ssh/server-1")).unwrap(),
        "ssh private key"
    );
    assert!(!new_data_dir.join("backups").exists());

    for dir in [data_dir, workdir, new_data_dir] {
        std::fs::remove_dir_all(dir).unwrap();
    }
    Ok(())
}

#[laravel::test]
async fn a_hub_backup_records_the_destination_it_missed(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("s3.example.com/*", client::failed_connection());
    destination().await?;
    create!(S3Destination {
        name: "far",
        endpoint: "https://s3.example.com",
        region: "garage",
        bucket: "backups",
        access_key: "GK123",
        secret_key: "secret",
        path_style: true,
        priority: 1,
    })
    .await?;
    create!(RecoveryKey {
        recipient: &bundle::generate_recovery_key().recipient
    })
    .await?;
    let data_dir = scratch("missed-data");
    let hub = Hub {
        data_dir: data_dir.display().to_string(),
        ..app.config().section::<Hub>().clone()
    };
    let workdir = scratch("missed-work");
    std::fs::create_dir_all(workdir.join("stage")).unwrap();
    std::fs::write(workdir.join("stage/database.sqlite"), "sqlite bytes").unwrap();

    let backup = hub_backups::create("manual").await?;
    hub_backups::seal_and_store(&backup, &hub, &workdir, "database.sqlite", &mut String::new())
        .await
        .unwrap();

    let saved = HubBackup::find_or_fail(backup.id).await?;
    assert_eq!(saved.stored_on.as_deref(), Some("garage"));
    let missed = saved.missed.expect("the far one is on record");
    assert!(missed.contains("far"), "{missed}");
    let destinations = S3Destination::by_priority().await?;
    assert_eq!(destinations[0].status, "new", "{:?}", destinations[0].status_detail);
    assert_eq!(
        destinations[1].status, "failed",
        "it was asked again, and still says no"
    );
    assert!(destinations[1].checked_at.is_some() && destinations[1].status_detail.is_some());

    for dir in [data_dir, workdir] {
        std::fs::remove_dir_all(dir).unwrap();
    }
    Ok(())
}

#[laravel::test]
async fn the_restored_app_key_replaces_the_one_in_the_env_file(_app: Application) -> laravel::Result<()> {
    let dir = scratch("env");
    let env = dir.join("hub.env");
    std::fs::write(
        &env,
        "APP_URL=https://hub.example\nAPP_KEY=base64:new\nDB_CONNECTION=mariadb\n",
    )
    .unwrap();

    hub_backups::write_app_key(&env, "base64:old").unwrap();

    assert_eq!(
        std::fs::read_to_string(&env).unwrap(),
        "APP_URL=https://hub.example\nAPP_KEY=base64:old\nDB_CONNECTION=mariadb\n"
    );
    std::fs::remove_dir_all(dir).unwrap();
    Ok(())
}

#[laravel::test]
async fn the_restore_sheet_lists_every_destination_with_its_keys(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    destination().await?;

    app.get("/backups/restore-sheet")
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_header("cache-control", "no-store")
        .assert_see("secret key: secret")
        .assert_see("hub:restore --endpoint http://10.213.7.2:3900 --bucket backups");

    Ok(())
}
