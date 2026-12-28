use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::Duration;

use app::models::{Backup, BackupCopy, Deployment, Project, S3Destination, Service, User};
use app::support::backup_identity::Identity;
use app::support::machines::Busy;
use app::support::{backups, deploys, operations};
use hub_ops::archive::{TAR_END, gzip, tar_header, tar_padding};
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::tz::TimeZone;

mod storage;

use storage::Storage;

const COMPOSE: &str = "services:\n  db:\n    image: docker.io/library/mariadb:11.8.5\n    volumes: ['data:/var/lib/mysql']\nvolumes:\n  data:\n";

static DATA: LazyLock<PathBuf> =
    LazyLock::new(|| std::env::temp_dir().join(format!("rizzy-uploads-{}", std::process::id())));

fn hub() -> Application {
    app::testing::configure()
        .with_env("HUB_DATA_DIR", DATA.to_string_lossy())
        .create()
}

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

    unlock(app, &login).await
}

async fn unlock(app: &Application, session: &TestResponse) -> laravel::Result<TestResponse> {
    Ok(app
        .post("/unlock")
        .with_cookies_from(session)
        .form([("password", "correct-horse")])
        .await)
}

async fn service(name: &str, compose: &str) -> laravel::Result<Service> {
    let project = create!(Project { name: "Lab" }).await?;

    create!(Service {
        project: &project,
        name,
        app_name: Service::app_name_for(name),
        compose,
        status: "running",
        backup_enabled: true,
    })
    .await
}

/// What `podman volume export` made of a volume with one file.
async fn archive(entry: Vec<u8>, data: &[u8]) -> Vec<u8> {
    let tar = [
        entry,
        data.to_vec(),
        vec![0; tar_padding(data.len() as u64)],
        TAR_END.to_vec(),
    ]
    .concat();

    gzipped(&tar).await
}

async fn gzipped(bytes: &[u8]) -> Vec<u8> {
    let mut gzipped = Vec::new();
    gzip(&mut &bytes[..], &mut gzipped).await.unwrap();
    gzipped
}

/// A backup of a service as it is downloaded, with this archive as its only volume.
struct Bundle {
    manifest: serde_json::Value,
    files: Vec<(String, Vec<u8>)>,
}

impl Bundle {
    async fn of(service: &Service) -> laravel::Result<Self> {
        let volume = archive(tar_header("./note", 5, 0), b"hello").await;
        let mut identity = Identity::of_saved(service).await?.unwrap();
        identity.volumes[0].size = volume.len() as u64;
        let mut manifest = serde_json::to_value(&identity)?;
        manifest["databases"] = json!([
            { "service": "db", "engine": "mariadb", "version": "11.8.5", "file": "dumps/db.sql", "size": 9 }
        ]);

        Ok(Self {
            manifest,
            files: vec![
                ("volumes/data.tar.gz".into(), volume),
                ("dumps/db.sql".into(), b"select 1;".to_vec()),
            ],
        })
    }

    /// With another archive as its volume.
    fn holding(mut self, volume: Vec<u8>) -> Self {
        self.manifest["volumes"][0]["size"] = json!(volume.len());
        self.files[0].1 = volume;
        self
    }

    fn tar(&self) -> Vec<u8> {
        let manifest = ("manifest.json".to_owned(), self.manifest.to_string().into_bytes());
        let mut tar = Vec::new();
        for (name, data) in std::iter::once(&manifest).chain(&self.files) {
            tar.extend(tar_header(name, data.len() as u64, 0));
            tar.extend(data);
            tar.resize(tar.len() + tar_padding(data.len() as u64), 0);
        }
        tar.extend(TAR_END);
        tar
    }
}

/// A browser that sends one file.
struct Browser<'a> {
    app: &'a Application,
    session: TestResponse,
}

impl Browser<'_> {
    async fn begin(&self, service: &Service, size: usize) -> String {
        let answer = self
            .app
            .post(format!("/services/{}/backup-uploads", service.uuid))
            .with_cookies_from(&self.session)
            .json(json!({ "size": size }))
            .await;
        assert_eq!(answer.status(), 201, "{}", answer.text());

        body(&answer)["upload"].as_str().unwrap().to_owned()
    }

    async fn put(&self, upload: &str, offset: usize, bytes: &[u8]) -> TestResponse {
        self.app
            .put(format!("/backup-uploads/{upload}/parts?offset={offset}"))
            .with_cookies_from(&self.session)
            .header("accept", "application/json")
            .header("content-type", "application/octet-stream")
            .header("x-hub-poll", "1")
            .body(bytes.to_vec())
            .await
    }

    async fn progress(&self, upload: &str) -> TestResponse {
        self.app
            .get(format!("/backup-uploads/{upload}"))
            .with_cookies_from(&self.session)
            .header("accept", "application/json")
            .header("x-hub-poll", "1")
            .await
    }

    async fn complete(&self, upload: &str) -> TestResponse {
        self.app
            .post(format!("/backup-uploads/{upload}/completions"))
            .with_cookies_from(&self.session)
            .json(json!({ "accepts": "major" }))
            .await
    }

    /// Sends the whole file and waits until the hub made up its mind.
    async fn send(&self, service: &Service, file: &[u8]) -> laravel::Result<Result<Backup, String>> {
        let upload = self.begin(service, file.len()).await;
        let answer = self.put(&upload, 0, file).await;
        if answer.status() != 200 {
            return Ok(Err(body(&answer)["error"].as_str().unwrap().to_owned()));
        }
        let answer = self.complete(&upload).await;
        if answer.status() != 202 {
            return Ok(Err(body(&answer)["error"].as_str().unwrap().to_owned()));
        }
        for _ in 0..400 {
            let progress = body(&self.progress(&upload).await);
            if progress["state"] == "refused" {
                return Ok(Err(progress["error"].as_str().unwrap().to_owned()));
            }
            if progress["state"] == "stored" {
                let backup = Backup::query()
                    .filter(Backup::service_id.eq(service.id))
                    .order_by(Backup::id.desc())
                    .first()
                    .await?
                    .unwrap();
                if !backup.is_active() {
                    return Ok(Ok(backup));
                }
            }
            laravel::task::sleep(Duration::from_millis(20)).await;
        }
        panic!("the hub never made up its mind");
    }
}

fn body(answer: &TestResponse) -> serde_json::Value {
    serde_json::from_str(&answer.text()).unwrap_or_else(|_| panic!("{}", answer.text()))
}

#[laravel::test(app = crate::hub)]
async fn a_downloaded_backup_becomes_one_of_another_service(app: Application) -> laravel::Result<()> {
    let (storage, _http) = Storage::new().await?;
    let mut browser = Browser {
        app: &app,
        session: unlocked(&app).await?,
    };
    let shop = service("Shop", COMPOSE).await?;
    let wiki = service("Wiki", COMPOSE).await?;
    let bundle = Bundle::of(&shop).await?;
    let file = bundle.tar();
    let upload = browser.begin(&wiki, file.len()).await;

    // What doesn't fit shows as soon as the manifest is there.
    let answer = browser.put(&upload, 0, &file[..100]).await;
    assert_eq!(body(&answer)["comparison"], json!(null));
    let half = file.len() / 2;
    let answer = body(&browser.put(&upload, 100, &file[100..half]).await);
    assert_eq!(
        (&answer["received"], &answer["comparison"]["level"]),
        (&json!(half), &json!("slight"))
    );

    // A part that came through without its answer is not written twice.
    let again = browser.put(&upload, 100, &file[100..half]).await;
    assert_eq!(
        (again.status().as_u16(), body(&again)),
        (409, json!({ "received": half }))
    );

    // The parts don't keep the hub unlocked. Once it is unlocked again, the upload goes on.
    app.travel(61.minutes());
    assert_eq!(browser.put(&upload, half, &file[half..]).await.status(), 403);
    assert_eq!(browser.progress(&upload).await.status(), 403);
    browser.session = unlock(&app, &browser.session).await?;
    assert_eq!(body(&browser.progress(&upload).await)["received"], half);
    assert_eq!(browser.complete(&upload).await.status(), 422, "it is not all there");
    assert_eq!(browser.put(&upload, half, &file[half..]).await.status(), 200);

    // Nothing that differs is stored before somebody agreed to it.
    for accepts in [json!({}), json!({ "accepts": "none" })] {
        let answer = app
            .post(format!("/backup-uploads/{upload}/completions"))
            .with_cookies_from(&browser.session)
            .json(accepts)
            .await;
        assert_eq!(answer.status(), 409);
        assert_eq!(body(&answer)["comparison"]["level"], "slight");
    }
    app.assert_database_count("backups", 0).await;
    assert_eq!(browser.complete(&upload).await.status(), 202);

    let mut backup = None;
    for _ in 0..400 {
        backup = Backup::query().filter(Backup::status.eq("succeeded")).first().await?;
        if backup.is_some() {
            break;
        }
        laravel::task::sleep(Duration::from_millis(20)).await;
    }
    let backup = backup.expect("it was stored");
    let volume = format!("{}_data", wiki.app_name);
    assert_eq!((backup.service_id, backup.trigger.as_str()), (wiki.id, "upload"));
    assert_eq!(
        (backup.volume_names(), backup.dump_names()),
        (vec![volume.as_str()], vec!["db.sql"])
    );
    assert_eq!(
        serde_json::to_value(&backup.identity.as_ref().unwrap().0)?,
        bundle.manifest
    );
    assert_eq!(storage.get(&backup.key(&volume)).as_ref(), Some(&bundle.files[0].1));
    assert_eq!(
        storage.get(&backup.dump_key("db.sql")).as_deref(),
        Some(b"select 1;".as_slice())
    );
    assert_eq!(storage.keys().len(), 3);
    assert!(!DATA.join("backups").join(format!("upload-{}", backup.uuid)).exists());

    app.get(format!("/backups/{}/comparison", backup.uuid))
        .with_cookies_from(&browser.session)
        .await
        .assert_ok()
        .assert_json_path("level", "slight");
    app.get(format!("/services/{}", wiki.uuid))
        .with_cookies_from(&browser.session)
        .await
        .assert_inertia()
        .equals("backups.rows.0.trigger", "upload")
        .equals("backups.rows.0.from.service", "Shop")
        .equals("backups.rows.0.belongs.service", "Shop")
        .equals("backups.rows.0.belongs.is_saved_file", true);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_file_that_is_no_whole_backup_is_refused(app: Application) -> laravel::Result<()> {
    let (storage, _http) = Storage::new().await?;
    let browser = Browser {
        app: &app,
        session: unlocked(&app).await?,
    };
    let wiki = service("Wiki", COMPOSE).await?;
    let bundle = async || Bundle::of(&wiki).await;
    let manifest = async |change: fn(&mut serde_json::Value)| {
        let mut bundle = Bundle::of(&wiki).await?;
        change(&mut bundle.manifest);
        Ok::<_, laravel::Error>(bundle.tar())
    };
    // A header of a hard link, a device or a name that leads out, with its checksum.
    let odd = |name: &str, kind: u8, target: &str| {
        let mut header = tar_header("x", 0, 0);
        header[..100].fill(0);
        header[..name.len()].copy_from_slice(name.as_bytes());
        header[156] = kind;
        header[157..157 + target.len()].copy_from_slice(target.as_bytes());
        header[148..156].fill(b' ');
        let sum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
        header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        header
    };
    let whole = bundle().await?.tar();
    let mut extra = bundle().await?;
    extra.files.push(("volumes/more.tar.gz".into(), vec![1]));
    let mut twice = bundle().await?;
    twice.files.push(twice.files[1].clone());
    let mut missing = bundle().await?;
    missing.files.pop();
    let volume = bundle().await?.files[0].1.clone();
    let cut = archive(tar_header("./note", 5000, 0), b"hello").await;

    for (what, file, says) in [
        ("something else", vec![b'x'; 4096], "not a backup that was downloaded"),
        ("no end", whole[..whole.len() - 1024].to_vec(), "damaged"),
        ("an unknown file", extra.tar(), "doesn't name"),
        ("a doubled file", twice.tar(), "doesn't name"),
        ("a missing file", missing.tar(), "dumps/db.sql is missing"),
        (
            "a wrong size",
            manifest(|it| it["databases"][0]["size"] = json!(8)).await?,
            "its manifest says 8",
        ),
        (
            "another format",
            manifest(|it| it["format"] = json!(2)).await?,
            "Another version",
        ),
        (
            "no volumes",
            manifest(|it| it["volumes"] = json!([])).await?,
            "holds no volume",
        ),
        (
            "a volume that leads out",
            manifest(|it| {
                it["volumes"][0]["name"] = json!("../../x");
                it["volumes"][0]["file"] = json!("volumes/../../x.tar.gz");
            })
            .await?,
            "names a file no backup",
        ),
        (
            "a volume called otherwise than its file",
            manifest(|it| it["volumes"][0]["name"] = json!("other")).await?,
            "names a file no backup",
        ),
        (
            "a line break in a dump's name",
            manifest(|it| it["databases"][0]["file"] = json!("dumps/db.sql\nx")).await?,
            "names a file no backup",
        ),
        (
            "a gzip that is no tar",
            bundle().await?.holding(gzipped(&[7; 3000]).await).tar(),
            "can't be used",
        ),
        ("a tar cut short", bundle().await?.holding(cut).tar(), "can't be used"),
        (
            "a gzip cut short",
            bundle().await?.holding(volume[..volume.len() - 4].to_vec()).tar(),
            "can't be used",
        ),
        ("no gzip", bundle().await?.holding(vec![0; 1024]).tar(), "can't be used"),
        (
            "a path out",
            bundle().await?.holding(archive(odd("../x", b'0', ""), b"").await).tar(),
            "leads out",
        ),
        (
            "a hard link out",
            bundle()
                .await?
                .holding(archive(odd("x", b'1', "/etc/passwd"), b"").await)
                .tar(),
            "hard link",
        ),
        (
            "a device",
            bundle().await?.holding(archive(odd("sda", b'4', ""), b"").await).tar(),
            "device or a pipe",
        ),
        (
            "a pipe",
            bundle().await?.holding(archive(odd("pipe", b'6', ""), b"").await).tar(),
            "device or a pipe",
        ),
    ] {
        match browser.send(&wiki, &file).await? {
            Ok(_) => panic!("{what} was taken"),
            Err(error) => assert!(error.contains(says), "{what}: {error}"),
        }
    }
    app.assert_database_count("backups", 0).await;
    assert_eq!(storage.keys(), [""; 0]);

    Ok(())
}

/// The page asks again when it heard no answer, while the hub still reads.
#[laravel::test(app = crate::hub)]
async fn an_upload_completed_twice_becomes_one_backup(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let _storage = Storage::new().await?;
    let wiki = service("Wiki", COMPOSE).await?;
    let browser = Browser { app: &app, session };
    let file = Bundle::of(&wiki).await?.tar();
    let other = browser.begin(&wiki, file.len()).await;

    let asked = async {
        for round in 1..=5 {
            let upload = browser.begin(&wiki, file.len()).await;
            assert_eq!(browser.put(&upload, 0, &file).await.status(), 200);
            let (one, two, progress) = tokio::join!(
                browser.complete(&upload),
                browser.complete(&upload),
                browser.progress(&other)
            );
            assert_eq!(
                (one.status().as_u16(), two.status().as_u16()),
                (202, 202),
                "{} {}",
                one.text(),
                two.text()
            );
            assert_eq!(body(&progress)["state"], "receiving");
            while body(&browser.progress(&upload).await)["state"] != "stored" {
                laravel::task::sleep(Duration::from_millis(20)).await;
            }
            assert_eq!(browser.complete(&upload).await.status(), 202);
            assert_eq!(body(&browser.progress(&upload).await)["state"], "stored");
            app.assert_database_count("backups", round).await;
        }
    };
    laravel::task::timeout(Duration::from_secs(60), asked)
        .await
        .expect("nothing waits for ever");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn an_upload_takes_only_what_was_announced(app: Application) -> laravel::Result<()> {
    let browser = Browser {
        app: &app,
        session: unlocked(&app).await?,
    };
    let wiki = service("Wiki", COMPOSE).await?;
    let ask = async |size: u64| {
        let answer = app
            .post(format!("/services/{}/backup-uploads", wiki.uuid))
            .with_cookies_from(&browser.session)
            .json(json!({ "size": size }))
            .await;
        body(&answer)["error"].as_str().unwrap_or_default().to_owned()
    };
    assert!(ask(10).await.contains("Add an S3 destination"));
    let (_storage, _http) = Storage::new().await?;
    assert!(ask(u64::MAX / 2).await.contains("left for uploads"));

    let upload = browser.begin(&wiki, 10).await;
    assert_eq!(browser.put(&upload, 5, b"hello").await.status(), 409);
    assert_eq!(browser.put(&upload, 0, b"more than ten").await.status(), 422);
    assert_eq!(browser.progress(&upload).await.status(), 404, "it was let go");
    for other in ["../../etc", "x", "01a2ba19-0d0a-7b4c-b7b8-18748cdce524"] {
        assert_eq!(browser.progress(other).await.status(), 404, "{other}");
    }

    let upload = browser.begin(&wiki, 10).await;
    app.delete(format!("/backup-uploads/{upload}"))
        .with_cookies_from(&browser.session)
        .await
        .assert_no_content();
    assert_eq!(browser.progress(&upload).await.status(), 404);

    Ok(())
}

/// Each counts on the same free space, which the hub's database needs too.
#[laravel::test(app = crate::hub)]
async fn uploads_leave_room_for_each_other(app: Application) -> laravel::Result<()> {
    let browser = Browser {
        app: &app,
        session: unlocked(&app).await?,
    };
    let wiki = service("Wiki", COMPOSE).await?;
    let (_storage, _http) = Storage::new().await?;
    let uploads = DATA.join("uploads");
    std::fs::create_dir_all(&uploads)?;
    let most = hub_ops::archive::room_at(&uploads)? as usize / 5 * 3;

    let first = browser.begin(&wiki, most).await;
    let answer = app
        .post(format!("/services/{}/backup-uploads", wiki.uuid))
        .with_cookies_from(&browser.session)
        .json(json!({ "size": most }))
        .await;
    assert_eq!(answer.status(), 422, "{}", answer.text());
    assert!(answer.text().contains("left for uploads"), "{}", answer.text());

    // One nobody goes on with holds no room.
    let part = std::fs::File::options()
        .append(true)
        .open(uploads.join(format!("{first}.part")))?;
    part.set_modified(std::time::SystemTime::now() - Duration::from_secs(16 * 60))?;
    let second = browser.begin(&wiki, most).await;

    // The disk filled up since.
    let part = uploads.join(format!("{second}.part"));
    std::fs::remove_file(&part)?;
    std::os::unix::fs::symlink("/dev/full", &part)?;
    let answer = browser.put(&second, 0, b"hello").await;
    assert_eq!(answer.status(), 422);
    assert!(answer.text().contains("The hub's disk is full"), "{}", answer.text());
    assert_eq!(browser.progress(&second).await.status(), 404, "it was let go");
    std::fs::remove_file(uploads.join(format!("{first}.part")))?;
    std::fs::remove_file(uploads.join(format!("{first}.json")))?;

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn an_upload_no_storage_takes_is_kept_to_try_again(app: Application) -> laravel::Result<()> {
    let (storage, _http) = Storage::new().await?;
    let browser = Browser {
        app: &app,
        session: unlocked(&app).await?,
    };
    let wiki = service("Wiki", COMPOSE).await?;
    let file = Bundle::of(&wiki).await?.tar();
    let upload = browser.begin(&wiki, file.len()).await;
    browser.put(&upload, 0, &file).await;

    let kept = {
        storage.is_down(true);
        assert_eq!(browser.complete(&upload).await.status(), 202);
        let mut progress = json!(null);
        for _ in 0..400 {
            progress = body(&browser.progress(&upload).await);
            if progress["state"] == "unstored" {
                break;
            }
            laravel::task::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(progress["state"], "unstored", "{progress}");
        assert!(progress["error"].as_str().unwrap().contains("The hub keeps the file"));
        let garage = S3Destination::query().first().await?.unwrap();
        assert_eq!(garage.status, "failed", "its page says what it just did");
        assert!(garage.status_detail.is_some() && garage.checked_at.is_some());

        // Nobody sends gigabytes for nothing.
        let answer = app
            .post(format!("/services/{}/backup-uploads", wiki.uuid))
            .with_cookies_from(&browser.session)
            .json(json!({ "size": 10 }))
            .await;
        assert_eq!(answer.status(), 422);
        assert!(
            answer.text().contains("No storage takes a backup now"),
            "{}",
            answer.text()
        );

        Backup::query().first().await?.unwrap()
    };
    let folder = DATA.join("backups").join(format!("upload-{}", kept.uuid));
    assert!(folder.exists());
    let page = format!("/services/{}", wiki.uuid);
    app.get(&page)
        .with_cookies_from(&browser.session)
        .await
        .assert_inertia()
        .equals("backups.rows.0.can_store_again", true);

    storage.is_down(false);
    let again = async || {
        app.post(format!("/backups/{}/retries", kept.uuid))
            .with_cookies_from(&browser.session)
            .from(&page)
            .await
            .assert_redirect();
    };
    again().await;
    for _ in 0..400 {
        if Backup::find_or_fail(kept.id).await?.status == "succeeded" {
            break;
        }
        laravel::task::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(Backup::find_or_fail(kept.id).await?.status, "succeeded");
    assert_eq!(storage.keys().len(), 3);
    assert!(!folder.exists());

    again().await;
    let answer = app.get(&page).with_cookies_from(&browser.session).await;
    assert!(answer.text().contains("The hub no longer has the file"));

    Ok(())
}

/// It only goes to the storage, and stays until somebody deletes it.
#[laravel::test(app = crate::hub)]
async fn an_upload_is_in_nobodys_way_and_never_one_of_the_schedules(app: Application) -> laravel::Result<()> {
    let (_storage, _http) = Storage::new().await?;
    let mut wiki = service("Wiki", COMPOSE).await?;
    update!(wiki {
        backup_inherits: false,
        backup_keep: 1
    })
    .await?;
    app.travel_to("2026-12-13T03:30:00Z".parse::<Timestamp>().unwrap());
    let mut upload = backups::create(&wiki, "upload").await?;
    update!(upload { status: "running" }).await?;

    assert!(!deploys::busy(&wiki).await? && !backups::running(&wiki).await?);
    assert!(Busy::load().await?.is_idle());
    assert_eq!(backups::due(&TimeZone::UTC).await?.len(), 1);
    let made = backups::claim(&wiki, "manual").await?.expect("nothing is in its way");
    made.delete().await?;

    update!(upload { status: "succeeded" }).await?;
    update!(BackupCopy::query() { status: "succeeded" }).await?;
    assert!(Backup::latest_restorable(wiki.id).await?.is_none());
    for _ in 0..2 {
        let mut good = backups::create(&wiki, "manual").await?;
        update!(good { status: "succeeded" }).await?;
        update!(BackupCopy::query() { status: "succeeded" }).await?;
    }
    backups::prune(&wiki).await?;
    app.assert_database_count("backups", 2).await;
    assert!(Backup::find(upload.id).await?.is_some());

    let mut cut = backups::create(&wiki, "upload").await?;
    update!(cut {
        status: "running",
        runner: Some("web-gone".to_owned())
    })
    .await?;
    app.travel(3.minutes());
    backups::recover().await?;
    let cut = Backup::find_or_fail(cut.id).await?;
    assert!(cut.log.unwrap_or_default().contains("try again"));

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_backup_is_deleted_with_its_files_or_stays(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let (storage, http) = Storage::new().await?;
    let wiki = service("Wiki", COMPOSE).await?;
    let mut backup = backups::create(&wiki, "manual").await?;
    update!(backup {
        volumes: Some("wiki_data".to_owned()),
        runner: Some(operations::runner()),
    })
    .await?;
    storage.put(&backup.key("wiki_data"), b"x");
    let kept = DATA.join("backups").join(format!("upload-{}", backup.uuid));
    std::fs::create_dir_all(&kept)?;
    let page = format!("/services/{}", wiki.uuid);
    let delete = async || {
        app.delete(format!("/backups/{}", backup.uuid))
            .with_cookies_from(&session)
            .from(&page)
            .await
            .assert_redirect();
        app.get(&page).with_cookies_from(&session).await.text()
    };

    assert!(delete().await.contains("It is still being made"));
    let row = Backup::query().filter(Backup::id.eq(backup.id));
    update!(row { status: "succeeded" }).await?;
    let mut restore = create!(Deployment {
        service: &wiki,
        action: "restore",
        status: "running",
        runner: operations::runner(),
        heartbeat_at: laravel::now(),
    })
    .await?;
    assert!(delete().await.contains("The service is being restored"));
    update!(restore { status: "succeeded" }).await?;

    let far = create!(S3Destination {
        name: "far",
        endpoint: "https://s3.example.com",
        region: "garage",
        bucket: "backups",
        access_key: "GK123",
        secret_key: "secret",
        priority: 1,
    })
    .await?;
    create!(BackupCopy {
        backup: &backup,
        s3_destination: &far,
        status: "succeeded",
    })
    .await?;
    let _http = http.with("*s3.example.com/*", laravel::http::client::failed_connection());
    assert!(delete().await.contains("far still has a copy"));
    assert!(kept.exists());
    assert_eq!(storage.keys(), [""; 0]);
    let left = BackupCopy::query().pluck(BackupCopy::s3_destination_id).await?;
    assert_eq!(left, [far.id], "the copy that is gone is not listed any more");

    far.delete().await?;
    assert!(delete().await.contains("Deleted the backup."));
    app.assert_database_count("backups", 0).await;
    assert!(!kept.exists());

    Ok(())
}
