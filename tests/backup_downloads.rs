use app::models::{Backup, BackupCopy, HubBackup, Project, RecoveryKey, Service, User};
use app::support::backup_identity::Identity;
use app::support::backups;
use laravel::db::Json;
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

mod storage;

use storage::Storage;

const COMPOSE: &str = "services:\n  db:\n    image: docker.io/library/mariadb:11.8.5\n    volumes: ['data:/var/lib/mysql']\nvolumes:\n  data:\n";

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

async fn wiki() -> laravel::Result<Service> {
    let project = create!(Project { name: "Lab" }).await?;

    create!(Service {
        project: &project,
        name: "Wiki",
        app_name: "wiki-ab12cd",
        compose: COMPOSE,
        env: Some("DB_PASSWORD=hunter2"),
        status: "running",
    })
    .await
}

/// A good backup of a volume and a dump, whose files the storage holds.
async fn stored(service: &Service, storage: &Storage) -> laravel::Result<Backup> {
    let mut backup = backups::create(service, "manual").await?;
    update!(backup {
        status: "succeeded",
        volumes: Some("wiki-ab12cd_data".to_owned()),
        dumps: Some("db.sql".to_owned()),
    })
    .await?;
    update!(BackupCopy::query().filter(BackupCopy::backup_id.eq(backup.id)) { status: "succeeded" }).await?;
    storage.put(&backup.key("wiki-ab12cd_data"), &[7; 700]);
    storage.put(&backup.dump_key("db.sql"), b"select 1;");

    Ok(backup)
}

/// The files of a tar by name, read by its own rules.
fn untarred(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let path = std::env::temp_dir().join(format!("rizzy-download-{}.tar", laravel::str::random(8)));
    std::fs::write(&path, bytes).unwrap();
    let members = hub_ops::archive::members(&path).unwrap();
    std::fs::remove_file(&path).unwrap();

    members
        .into_iter()
        .map(|member| {
            let start = member.offset as usize;
            (member.name, bytes[start..start + member.size as usize].to_vec())
        })
        .collect()
}

#[laravel::test]
async fn a_backup_is_downloaded_as_one_tar_with_its_manifest_first(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let (storage, _http) = Storage::new().await?;
    let service = wiki().await?;
    let mut backup = stored(&service, &storage).await?;
    let mut identity = Identity::of_row(&backup, &[700], &[9]).await?;
    identity.legacy = false;
    identity.variables = vec!["DB_PASSWORD".into()];
    update!(backup {
        identity: Some(Json(identity.clone()))
    })
    .await?;

    let answer = app
        .get(format!("/backups/{}/download", backup.uuid))
        .with_cookies_from(&session)
        .await;
    answer.assert_ok().assert_header("x-content-type-options", "nosniff");
    let disposition = answer.header("content-disposition").unwrap_or_default().to_owned();
    assert!(
        disposition.contains("wiki-20") && disposition.contains(".tar"),
        "{disposition}"
    );
    let bytes = answer.text().into_bytes();
    assert_eq!(answer.header("content-length"), Some(bytes.len().to_string().as_str()));

    let files = untarred(&bytes);
    let names: Vec<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["manifest.json", "volumes/data.tar.gz", "dumps/db.sql"]);
    assert_eq!(serde_json::from_slice::<Identity>(&files[0].1)?, identity);
    assert_eq!(files[1].1, [7; 700]);
    assert_eq!(files[2].1, b"select 1;");
    assert!(!String::from_utf8_lossy(&bytes).contains("hunter2"));

    app.get(format!("/backups/{}/dumps/db.sql", backup.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_see("select 1;");
    app.get(format!("/backups/{}/dumps/other.sql", backup.uuid))
        .with_cookies_from(&session)
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn an_older_backup_gets_a_manifest_that_says_so(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let (storage, _http) = Storage::new().await?;
    let backup = stored(&wiki().await?, &storage).await?;

    let answer = app
        .get(format!("/backups/{}/download", backup.uuid))
        .with_cookies_from(&session)
        .await;
    let files = untarred(answer.text().as_bytes());
    let manifest: serde_json::Value = serde_json::from_slice(&files[0].1)?;

    assert_eq!(manifest["legacy"], true);
    assert_eq!(manifest["service"]["name"], "Wiki");
    assert_eq!(
        manifest["volumes"][0],
        json!({ "name": "data", "file": "volumes/data.tar.gz", "size": 700, "used_by": [] })
    );

    Ok(())
}

#[laravel::test]
async fn a_backup_whose_files_are_gone_or_changed_is_said_on_the_page(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let (storage, _http) = Storage::new().await?;
    let service = wiki().await?;
    let mut backup = stored(&service, &storage).await?;
    let page = format!("/services/{}", service.uuid);
    let refused = async |uuid: String, says: &str| {
        let answer = app
            .get(format!("/backups/{uuid}/download"))
            .with_cookies_from(&session)
            .from(&page)
            .await;
        answer.assert_redirect_to(&page);
        app.get(&page)
            .with_cookies_from(&session)
            .await
            .assert_ok()
            .assert_see(says);
    };

    let mut identity = Identity::of_row(&backup, &[701], &[9]).await?;
    identity.legacy = false;
    update!(backup {
        identity: Some(Json(identity))
    })
    .await?;
    refused(backup.uuid.to_string(), "has 700 bytes there, not 701").await;
    update!(BackupCopy::query() { status: "failed" }).await?;
    refused(backup.uuid.to_string(), "No S3 destination has a copy").await;
    update!(backup { status: "running" }).await?;
    refused(backup.uuid.to_string(), "Only a finished backup").await;

    Ok(())
}

#[laravel::test]
async fn the_hubs_own_backup_comes_out_sealed(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let (storage, _http) = Storage::new().await?;
    let key = create!(RecoveryKey { recipient: "age1x" }).await?;
    let backup = create!(HubBackup {
        recovery_key: &key,
        trigger: "manual",
        status: "succeeded",
        key: "rizzy-hub/hub/20261228.tar.gz.age",
        size_bytes: 6,
        stored_on: Some("garage".to_owned()),
    })
    .await?;
    storage.put(&backup.key, b"sealed");

    let answer = app
        .get(format!("/hub-backups/{}/download", backup.uuid))
        .with_cookies_from(&session)
        .await;
    answer.assert_ok().assert_download("20261228.tar.gz.age");
    assert_eq!(answer.text(), "sealed");

    Ok(())
}
