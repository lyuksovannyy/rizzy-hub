//! How well each service is backed up, as the pages say it, and what the hub tells when a backup
//! that should be there is not. The clock is moved, the storage is faked, and no container runs.

use std::time::Duration;

use app::config::hub::Hub;
use app::models::{
    Backup, BackupCopy, BackupRemoval, Database, DatabaseBackup, Deployment, Held, HubBackup, Notification, Project,
    RecoveryKey, S3Destination, Service, User,
};
use app::support::notifications::Kind;
use app::support::{backup_removals, backups, health_watch, rollbacks, s3_checks};
use laravel::db::Json;
use laravel::http::client;
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use serde_json::{Value, json};

const COMPOSE: &str =
    "services:\n  web:\n    image: docker.io/library/nginx:1\n    volumes: ['data:/data']\nvolumes:\n  data:\n";
/// Three o'clock is when backups start here, and seven when they no longer do.
const NIGHT: &str = "2026-12-20T03:05:00Z";

fn hub() -> Application {
    app::testing::configure().with_env("HUB_TIMEZONE", "UTC").create()
}

fn hub_with_podman() -> Application {
    app::testing::with_fake_podman()
}

fn section(app: &Application) -> Hub {
    app.config().section::<Hub>().clone()
}

fn at(time: &str) -> Timestamp {
    time.parse().unwrap()
}

/// Signs in anew each time, because a session ends while the clock jumps.
async fn unlocked(app: &Application) -> laravel::Result<TestResponse> {
    if !User::query().exists().await? {
        create!(User {
            name: "Egor",
            email: "egor@example.test",
            password: "correct-horse"
        })
        .await?;
    }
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

async fn project() -> laravel::Result<Project> {
    create!(Project { name: "Lab" }).await
}

/// Backed up daily, and running since a good deploy just now.
async fn service(project: &Project, name: &str) -> laravel::Result<Service> {
    let service = create!(Service {
        project: project,
        name,
        app_name: Service::app_name_for(name),
        compose: COMPOSE,
        status: "running",
        backup_enabled: true,
        backup_enabled_at: laravel::now(),
    })
    .await?;
    operation(&service, "deploy").await?;

    Ok(service)
}

async fn operation(service: &Service, action: &str) -> laravel::Result<()> {
    create!(Deployment {
        service: service,
        action,
        status: "succeeded",
        finished_at: laravel::now(),
    })
    .await?;

    Ok(())
}

async fn destination(name: &str, host: &str) -> laravel::Result<S3Destination> {
    create!(S3Destination {
        name,
        endpoint: format!("http://{host}:3900"),
        region: "garage",
        bucket: "backups",
        access_key: "GK123",
        secret_key: "secret",
        path_style: true,
    })
    .await
}

/// One made now; a good one is held by every destination.
async fn backup(service: &Service, status: &str) -> laravel::Result<Backup> {
    let mut backup = backups::create(service, "schedule").await?;
    update!(backup {
        status,
        volumes: Some(format!("{}_data", service.app_name)),
        log: (status == "failed").then(|| "✗ disk full".to_owned()),
    })
    .await?;
    update!(BackupCopy::query().filter(BackupCopy::backup_id.eq(backup.id)) { status }).await?;

    Ok(backup)
}

/// One the hub runs on its own, backed up daily.
async fn database(project: &Project) -> laravel::Result<Database> {
    create!(Database {
        project: project,
        name: "shop",
        engine: "mariadb",
        version: "11",
        container: "shop-ab12cd",
        username: "shop",
        password: "secret",
        database_name: "shop",
        status: "running",
        backup_schedule: "daily",
    })
    .await
}

async fn dump(database: &Database, status: &str, stored_on: &str) -> laravel::Result<DatabaseBackup> {
    create!(DatabaseBackup {
        database: database,
        trigger: "schedule",
        status,
        key: "rizzy-hub/databases/one",
        stored_on: Some(stored_on.to_owned()),
    })
    .await
}

async fn hub_backup(key: &RecoveryKey) -> laravel::Result<HubBackup> {
    create!(HubBackup {
        recovery_key: key,
        trigger: "schedule",
        status: "succeeded",
        key: "rizzy-hub-self/one",
        stored_on: Some("garage".to_owned()),
    })
    .await
}

/// What the service's page says.
async fn report(app: &Application, service: &Service) -> laravel::Result<Value> {
    let session = unlocked(app).await?;
    let page = app
        .get(format!("/services/{}", service.uuid))
        .with_cookies_from(&session)
        .await;

    Ok(page
        .assert_ok()
        .assert_inertia()
        .prop("backup_plan.report")
        .cloned()
        .unwrap())
}

async fn standing(app: &Application, service: &Service) -> laravel::Result<String> {
    Ok(report(app, service).await?["standing"].as_str().unwrap().to_owned())
}

/// Sends the form a person saves.
async fn save(app: &Application, address: String, form: &[(&str, &str)]) -> laravel::Result<()> {
    let session = unlocked(app).await?;
    app.put(address)
        .with_cookies_from(&session)
        .form(form.to_vec())
        .await
        .assert_redirect();

    Ok(())
}

/// Enough looks for a problem to be told, and for its end.
async fn look(app: &Application) -> laravel::Result<()> {
    for _ in 0..3 {
        health_watch::check_backups(&section(app)).await?;
    }

    Ok(())
}

async fn told() -> laravel::Result<Vec<String>> {
    let notifications = Notification::query().order_by(Notification::id.asc()).get().await?;
    assert!(notifications.iter().all(|told| told.kind == Kind::Backups));

    Ok(notifications.into_iter().map(|told| told.title).collect())
}

async fn until(mut done: impl AsyncFnMut() -> laravel::Result<bool>) -> laravel::Result<()> {
    for _ in 0..400 {
        if done().await? {
            return Ok(());
        }
        laravel::task::sleep(Duration::from_millis(25)).await;
    }

    panic!("it never happened");
}

#[laravel::test(app = crate::hub)]
async fn a_service_says_how_well_it_is_backed_up(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-19T12:00:00Z"));
    let project = project().await?;
    let mut wiki = service(&project, "Wiki").await?;
    assert_eq!(standing(&app, &wiki).await?, "nowhere");
    destination("garage", "10.213.7.2").await?;
    let new = report(&app, &wiki).await?;
    assert_eq!(new["standing"], "scheduled");
    assert_eq!(new["next_at"], "2026-12-20T03:00:00Z");
    assert!(
        new["notes"][0]
            .as_str()
            .unwrap()
            .starts_with("garage is the only destination")
    );

    app.travel_to(at(NIGHT));
    let good = backup(&wiki, "succeeded").await?;
    app.travel_to(at("2026-12-20T12:00:00Z"));
    let fine = report(&app, &wiki).await?;
    assert_eq!(
        (&fine["standing"], &fine["reason"]),
        (&json!("protected"), &Value::Null)
    );
    assert_eq!(fine["next_at"], "2026-12-21T03:00:00Z");

    let b2 = destination("b2", "10.213.7.3").await?;
    let copy = create!(BackupCopy {
        backup: &good,
        s3_destination: &b2,
        status: "failed",
        detail: Some("no answer".to_owned()),
    })
    .await?;
    let partial = report(&app, &wiki).await?;
    assert_eq!(partial["standing"], "partial");
    assert_eq!(partial["detail"], "1 of 2 copies");
    assert_eq!(partial["reason"], "b2: no answer.");
    assert_eq!(partial["notes"], json!([]));
    copy.delete().await?;

    app.travel_to(at("2026-12-21T06:59:00Z"));
    assert_eq!(standing(&app, &wiki).await?, "protected");
    app.travel_to(at("2026-12-21T07:01:00Z"));
    assert_eq!(standing(&app, &wiki).await?, "missed");
    backup(&wiki, "failed").await?;
    let failed = report(&app, &wiki).await?;
    assert_eq!(failed["standing"], "failed");
    assert_eq!(failed["reason"], "The last try failed: disk full");
    app.travel_to(at("2026-12-22T07:06:00Z"));
    assert_eq!(standing(&app, &wiki).await?, "stale");

    // A file only the project's database could complete, say.
    let deploys = Deployment::query().filter(Deployment::service_id.eq(wiki.id));
    update!(deploys {
        compose: Some("services: [".to_owned())
    })
    .await?;
    assert_eq!(standing(&app, &wiki).await?, "unreadable");
    let deploys = Deployment::query().filter(Deployment::service_id.eq(wiki.id));
    update!(deploys {
        compose: Some("services: {web: {image: nginx}}".to_owned())
    })
    .await?;
    assert_eq!(standing(&app, &wiki).await?, "nothing");
    update!(wiki { status: "stopped" }).await?;
    assert_eq!(standing(&app, &wiki).await?, "idle");
    update!(wiki { backup_enabled: false }).await?;
    assert_eq!(standing(&app, &wiki).await?, "off");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn what_does_not_run_or_has_no_data_never_raises_an_alarm(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-01T12:00:00Z"));
    let project = create!(Project {
        name: "Lab",
        backup_enabled: true
    })
    .await?;
    let mut stopped = service(&project, "Stopped").await?;
    operation(&stopped, "stop").await?;
    update!(stopped { status: "stopped" }).await?;
    let mut blank = service(&project, "Blank").await?;
    update!(blank {
        compose: "",
        status: "new"
    })
    .await?;
    let mut never = service(&project, "Never deployed").await?;
    update!(never { status: "new" }).await?;
    let mut bare = service(&project, "Bare").await?;
    update!(bare {
        compose: "services: {web: {image: nginx}}"
    })
    .await?;
    let mut broken = service(&project, "Broken").await?;
    update!(broken { status: "failed" }).await?;

    // Without a storage first, then with one, a month on.
    look(&app).await?;
    app.travel_to(at("2027-01-05T12:00:00Z"));
    look(&app).await?;
    destination("garage", "10.213.7.2").await?;
    look(&app).await?;
    assert_eq!(told().await?, Vec::<String>::new());

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn one_that_was_stopped_for_a_month_starts_afresh(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-11-01T12:00:00Z"));
    destination("garage", "10.213.7.2").await?;
    let wiki = service(&project().await?, "Wiki").await?;
    app.travel_to(at("2026-11-02T03:05:00Z"));
    backup(&wiki, "succeeded").await?;
    app.travel_to(at("2026-11-02T12:00:00Z"));
    operation(&wiki, "stop").await?;
    app.travel_to(at("2026-12-05T12:00:00Z"));
    operation(&wiki, "deploy").await?;

    let back = report(&app, &wiki).await?;
    assert_eq!(back["standing"], "scheduled");
    assert_eq!(back["last_good_at"], "2026-11-02T03:05:00Z");
    look(&app).await?;
    assert_eq!(told().await?, Vec::<String>::new());

    // From its first night on it counts again.
    app.travel_to(at("2026-12-06T07:01:00Z"));
    assert_eq!(standing(&app, &wiki).await?, "missed");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_missed_night_is_told_once_and_again_when_it_is_made_up_for(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-19T12:00:00Z"));
    destination("garage", "10.213.7.2").await?;
    let project = project().await?;
    let wiki = service(&project, "Wiki").await?;
    app.travel_to(at(NIGHT));
    backup(&wiki, "succeeded").await?;

    app.travel_to(at("2026-12-21T07:05:00Z"));
    // The night isn't over while the hub still works through it.
    let shop = service(&project, "Shop").await?;
    let mut last = backup(&shop, "running").await?;
    look(&app).await?;
    assert_eq!(told().await?, Vec::<String>::new());
    update!(last { status: "succeeded" }).await?;
    look(&app).await?;
    assert_eq!(told().await?, ["Wiki was not backed up last night"]);
    let first = Notification::query().first().await?.expect("told");
    assert_eq!(first.path, Some(format!("/services/{}?tab=backups", wiki.uuid)));
    assert_eq!(
        first.body.as_deref(),
        Some(
            "None started between 03:00 and 07:00. The hub was off or busy. \
             The last good backup is from 20 Dec."
        )
    );

    // A failed try tells so itself, and doesn't end it.
    backup(&wiki, "failed").await?;
    look(&app).await?;
    assert_eq!(told().await?.len(), 1);
    backup(&wiki, "succeeded").await?;
    look(&app).await?;
    assert_eq!(told().await?[1..], ["Wiki is backed up again"]);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn an_old_backup_and_an_unreadable_file_are_told(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-19T12:00:00Z"));
    destination("garage", "10.213.7.2").await?;
    let project = project().await?;
    let wiki = service(&project, "Wiki").await?;
    let shop = service(&project, "Shop").await?;
    let deploys = Deployment::query().filter(Deployment::service_id.eq(shop.id));
    update!(deploys {
        compose: Some("services: {web: {image: 's3cret'".to_owned())
    })
    .await?;
    app.travel_to(at(NIGHT));
    backup(&wiki, "succeeded").await?;

    app.travel_to(at("2026-12-22T07:06:00Z"));
    look(&app).await?;
    assert_eq!(
        told().await?,
        ["Wiki has no good backup since 20 Dec", "Shop can't be backed up"]
    );
    for notification in Notification::query().get().await? {
        assert!(!notification.body.unwrap_or_default().contains("s3cret"));
    }

    // Switched off, it is nobody's concern any more.
    update!(Service::query() { backup_enabled: false }).await?;
    look(&app).await?;
    app.assert_database_count("health_problems", 0).await;
    assert_eq!(told().await?.len(), 2);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_lack_of_storage_is_told_once_for_the_whole_hub(app: Application) -> laravel::Result<()> {
    let project = project().await?;
    for name in ["Wiki", "Shop", "Photos"] {
        service(&project, name).await?;
    }
    look(&app).await?;
    assert_eq!(told().await?, ["Backups are on but have nowhere to go"]);
    destination("garage", "10.213.7.2").await?;
    look(&app).await?;
    assert_eq!(told().await?[1..], ["Backups have somewhere to go again"]);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn nights_before_there_was_a_storage_were_not_missed(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-01T12:00:00Z"));
    let wiki = service(&project().await?, "Wiki").await?;
    look(&app).await?;
    app.travel_to(at("2026-12-21T10:00:00Z"));
    destination("garage", "10.213.7.2").await?;
    look(&app).await?;
    assert_eq!(standing(&app, &wiki).await?, "scheduled");
    assert_eq!(
        told().await?,
        [
            "Backups are on but have nowhere to go",
            "Backups have somewhere to go again"
        ]
    );

    app.travel_to(at("2026-12-22T07:01:00Z"));
    look(&app).await?;
    assert_eq!(told().await?[2..], ["Wiki was not backed up last night"]);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn nights_before_a_schedule_was_changed_were_not_missed(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-01T12:00:00Z"));
    destination("garage", "10.213.7.2").await?;
    let project = project().await?;
    let mut hourly = service(&project, "Hour").await?;
    update!(hourly {
        backup_inherits: false,
        backup_schedule: "daily",
        backup_hour: 20
    })
    .await?;
    let mut weekly = service(&project, "Week").await?;
    update!(weekly {
        backup_inherits: false,
        backup_schedule: "weekly",
        backup_hour: 3
    })
    .await?;
    let mut lab = Project::find_or_fail(project.id).await?;
    update!(lab {
        backup_schedule: "weekly"
    })
    .await?;
    let mut follows = service(&project, "Follows").await?;
    update!(follows { backup_inherits: true }).await?;

    app.travel_to(at("2026-12-17T03:05:00Z"));
    backup(&weekly, "succeeded").await?;
    backup(&follows, "succeeded").await?;
    app.travel_to(at("2026-12-20T20:05:00Z"));
    backup(&hourly, "succeeded").await?;
    app.travel_to(at("2026-12-21T10:00:00Z"));
    look(&app).await?;

    let own = |hour| {
        [
            ("enabled", "1"),
            ("inherits", "0"),
            ("schedule", "daily"),
            ("hour", hour),
            ("keep", "3"),
        ]
    };
    save(&app, format!("/services/{}/backup-schedule", hourly.uuid), &own("3")).await?;
    save(&app, format!("/services/{}/backup-schedule", weekly.uuid), &own("3")).await?;
    let of_project = [("enabled", "0"), ("schedule", "daily"), ("hour", "3"), ("keep", "3")];
    save(&app, format!("/projects/{}/backup-settings", lab.uuid), &of_project).await?;
    look(&app).await?;
    assert_eq!(told().await?, Vec::<String>::new());
    for service in [&hourly, &weekly, &follows] {
        let report = report(&app, service).await?;
        assert_eq!(report["standing"], "scheduled", "{}", service.name);
        assert_eq!(report["next_at"], "2026-12-22T03:00:00Z");
    }

    // The first night of the new schedule counts. Saving it again unchanged forgives nothing.
    app.travel_to(at("2026-12-22T07:01:00Z"));
    save(&app, format!("/services/{}/backup-schedule", hourly.uuid), &own("3")).await?;
    save(&app, format!("/projects/{}/backup-settings", lab.uuid), &of_project).await?;
    look(&app).await?;
    assert_eq!(
        told().await?,
        ["Hour", "Week", "Follows"].map(|name| format!("{name} was not backed up last night"))
    );

    // Nor does another hour end what was told; a backup does.
    save(&app, format!("/services/{}/backup-schedule", hourly.uuid), &own("5")).await?;
    look(&app).await?;
    assert_eq!(standing(&app, &hourly).await?, "scheduled");
    assert_eq!(told().await?.len(), 3);
    backup(&hourly, "succeeded").await?;
    look(&app).await?;
    assert_eq!(told().await?[3..], ["Hour is backed up again"]);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_service_that_is_deployed_all_day_keeps_its_alarm(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-01T12:00:00Z"));
    destination("garage", "10.213.7.2").await?;
    let wiki = service(&project().await?, "Wiki").await?;
    app.travel_to(at("2026-12-02T03:05:00Z"));
    backup(&wiki, "succeeded").await?;

    for day in 2..=9 {
        app.travel_to(at(&format!("2026-12-0{day}T12:00:00Z")));
        for _ in 0..11 {
            operation(&wiki, "deploy").await?;
        }
        rollbacks::trim(&Service::find_or_fail(wiki.id).await?).await?;
        app.assert_database_count("deployments", 10).await;
        look(&app).await?;
    }
    assert_eq!(standing(&app, &wiki).await?, "stale");
    assert_eq!(told().await?, ["Wiki was not backed up last night"]);

    // Its Stop is trimmed as well, and what came before it stays forgotten.
    operation(&wiki, "stop").await?;
    app.travel_to(at("2027-01-09T12:00:00Z"));
    for _ in 0..11 {
        operation(&wiki, "deploy").await?;
    }
    rollbacks::trim(&Service::find_or_fail(wiki.id).await?).await?;
    app.assert_database_missing("deployments", json!({ "action": "stop" }))
        .await;
    assert_eq!(standing(&app, &wiki).await?, "scheduled");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_deploy_that_brings_a_failed_service_back_starts_afresh(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-11-01T12:00:00Z"));
    destination("garage", "10.213.7.2").await?;
    let wiki = service(&project().await?, "Wiki").await?;
    app.travel_to(at("2026-11-02T03:05:00Z"));
    backup(&wiki, "succeeded").await?;
    create!(Deployment {
        service: &wiki,
        action: "deploy",
        status: "failed",
        changed: Some(true),
        finished_at: laravel::now(),
    })
    .await?;
    app.travel_to(at("2026-12-05T12:00:00Z"));
    operation(&wiki, "deploy").await?;
    assert_eq!(standing(&app, &wiki).await?, "scheduled");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_database_or_the_hub_itself_wants_a_storage_too(app: Application) -> laravel::Result<()> {
    let mut database = database(&project().await?).await?;
    health_watch::check_backups(&section(&app)).await?;
    app.assert_database_count("health_problems", 1).await;
    update!(database { status: "stopped" }).await?;
    health_watch::check_backups(&section(&app)).await?;
    app.assert_database_count("health_problems", 0).await;

    create!(RecoveryKey { recipient: "age1abc" }).await?;
    look(&app).await?;
    assert_eq!(told().await?, ["Backups are on but have nowhere to go"]);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_database_of_its_own_is_judged_like_a_service(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-19T12:00:00Z"));
    destination("garage", "10.213.7.2").await?;
    let project = project().await?;
    let shop = database(&project).await?;
    app.travel_to(at(NIGHT));
    dump(&shop, "succeeded", "garage").await?;
    look(&app).await?;
    let verdict = async || -> laravel::Result<(Value, Value)> {
        let session = unlocked(&app).await?;
        let page = app
            .get(format!("/databases/{}", shop.uuid))
            .with_cookies_from(&session)
            .await;
        let own = page.assert_ok().assert_inertia().prop("report").cloned().unwrap();
        let page = app.get("/backups").with_cookies_from(&session).await;
        let row = page.assert_ok().assert_inertia().prop("services.0").cloned().unwrap();
        assert_eq!((&row["kind"], &row["name"]), (&json!("database"), &json!("shop")));
        assert_eq!(row["report"], own);
        let page = app
            .get(format!("/projects/{}", project.uuid))
            .with_cookies_from(&session)
            .await;
        let listed = page.assert_ok().assert_inertia().prop("databases.0.backup").cloned();
        assert_eq!(listed.unwrap(), own);

        Ok((own["standing"].clone(), row["needs_attention"].clone()))
    };
    assert_eq!(verdict().await?, (json!("protected"), json!(false)));

    app.travel_to(at("2026-12-21T07:01:00Z"));
    look(&app).await?;
    assert_eq!(verdict().await?, (json!("missed"), json!(true)));
    assert_eq!(told().await?, ["The database shop was not backed up last night"]);
    let first = Notification::query().first().await?.expect("told");
    assert_eq!(first.path, Some(format!("/databases/{}", shop.uuid)));

    app.travel_to(at("2026-12-22T07:06:00Z"));
    assert_eq!(verdict().await?, (json!("stale"), json!(true)));
    dump(&shop, "succeeded", "garage").await?;
    look(&app).await?;
    assert_eq!(told().await?[1..], ["The database shop is backed up again"]);

    // Fine for an hour, so what comes next is news of its own.
    for _ in 0..4 {
        look(&app).await?;
    }

    // Another hour is no missed backup, and one by day was not missed last night.
    app.travel_to(at("2026-12-22T18:00:00Z"));
    let hour = |hour| [("schedule", "daily"), ("keep", "3"), ("hour", hour)];
    let address = format!("/databases/{}/backup-schedule", shop.uuid);
    save(&app, address.clone(), &hour("13")).await?;
    look(&app).await?;
    assert_eq!(told().await?.len(), 2);
    app.travel_to(at("2026-12-23T17:01:00Z"));
    look(&app).await?;
    assert_eq!(told().await?[2..], ["The database shop missed its last backup"]);

    save(&app, address, &[("schedule", "off"), ("keep", "3"), ("hour", "13")]).await?;
    look(&app).await?;
    assert_eq!(verdict().await?, (json!("off"), json!(false)));
    app.assert_database_count("health_problems", 0).await;

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_database_that_was_down_starts_afresh(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-11-01T12:00:00Z"));
    destination("garage", "10.213.7.2").await?;
    let mut shop = database(&project().await?).await?;
    app.travel_to(at("2026-11-02T03:05:00Z"));
    dump(&shop, "succeeded", "garage").await?;
    update!(shop { status: "failed" }).await?;
    app.travel_to(at("2026-12-05T12:00:00Z"));
    look(&app).await?;
    update!(shop {
        status: "running",
        running_since: Some(laravel::now().timestamp())
    })
    .await?;
    look(&app).await?;
    assert_eq!(told().await?, Vec::<String>::new());
    app.travel_to(at("2026-12-06T07:01:00Z"));
    look(&app).await?;
    assert_eq!(told().await?, ["The database shop was not backed up last night"]);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_backup_whose_storage_was_removed_is_no_backup_of_the_hub(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-19T12:00:00Z"));
    let old = destination("old", "10.213.7.2").await?;
    destination("new", "10.213.7.3").await?;
    let key = create!(RecoveryKey { recipient: "age1abc" }).await?;
    app.travel_to(at(NIGHT));
    let mut backup = hub_backup(&key).await?;
    update!(backup {
        stored_on: Some("old".to_owned()),
        missed: Some("new has no copy (refused)".to_owned()),
    })
    .await?;
    let of_hub = async || -> laravel::Result<Value> {
        let session = unlocked(&app).await?;
        let page = app.get("/backups").with_cookies_from(&session).await;
        Ok(page.assert_ok().assert_inertia().prop("hub_report").cloned().unwrap())
    };
    let report = of_hub().await?;
    assert_eq!(
        (&report["standing"], &report["detail"]),
        (&json!("partial"), &json!("1 of 2 copies"))
    );

    // Another name is no other storage.
    let form = [
        ("name", "attic"),
        ("endpoint", "http://10.213.7.2:3900"),
        ("region", "garage"),
        ("bucket", "backups"),
        ("access_key", "GK123"),
        ("path_style", "1"),
    ];
    save(&app, format!("/s3/{}", old.uuid), &form).await?;
    assert_eq!(of_hub().await?["detail"], "1 of 2 copies");
    assert_eq!(
        HubBackup::find_or_fail(backup.id).await?.stored_on.as_deref(),
        Some("attic")
    );

    old.delete().await?;
    let report = of_hub().await?;
    assert_eq!(
        (&report["standing"], &report["last_good_at"]),
        (&json!("scheduled"), &Value::Null)
    );
    app.travel_to(at("2026-12-21T07:06:00Z"));
    look(&app).await?;
    assert_eq!(told().await?, ["The hub has no good backup"]);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_night_the_hub_did_not_back_itself_up_is_told(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-19T12:00:00Z"));
    destination("garage", "10.213.7.2").await?;
    let key = create!(RecoveryKey { recipient: "age1abc" }).await?;
    app.travel_to(at("2026-12-20T02:00:00Z"));
    hub_backup(&key).await?;
    look(&app).await?;
    app.travel_to(at("2026-12-21T07:00:00Z"));
    look(&app).await?;
    assert_eq!(told().await?, ["The hub was not backed up last night"]);
    hub_backup(&key).await?;
    look(&app).await?;
    assert_eq!(told().await?[1..], ["The hub is backed up again"]);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_silent_storage_is_told_and_over_again(app: Application) -> laravel::Result<()> {
    let hub = section(&app);
    app.travel_to(at("2026-12-20T01:55:00Z"));
    let mut garage = destination("garage", "10.213.7.2").await?;
    let sealed_after = garage.updated_at;
    {
        let http = client::fake().with("10.213.7.2*", client::failed_connection());
        s3_checks::check_due(&hub).await?;
        http.assert_nothing_sent();

        app.travel_to(at("2026-12-20T02:00:00Z"));
        s3_checks::check_due(&hub).await?;
        garage.refresh().await?;
        assert_eq!(garage.status, "failed");
        assert_eq!(
            garage.updated_at, sealed_after,
            "a later one outdates the restore sheet"
        );
        // Looking at its row again is no second answer.
        look(&app).await?;
        app.travel(15.minutes());
        s3_checks::check_due(&hub).await?;
        assert_eq!(told().await?, Vec::<String>::new());

        app.travel(45.minutes());
        s3_checks::check_due(&hub).await?;
        assert_eq!(told().await?, ["Backup storage garage doesn't answer"]);
    }

    let _http = client::fake();
    for _ in 0..2 {
        app.travel(60.minutes());
        s3_checks::check_due(&hub).await?;
    }
    assert_eq!(told().await?[1..], ["Backup storage garage takes backups again"]);
    assert_eq!(S3Destination::find_or_fail(garage.id).await?.status, "ok");

    garage.delete().await?;
    look(&app).await?;
    app.assert_database_count("health_problems", 0).await;

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_storage_that_works_is_asked_once_a_night(app: Application) -> laravel::Result<()> {
    let hub = section(&app);
    destination("garage", "10.213.7.2").await?;
    let http = client::fake();
    for time in ["2026-12-20T02:00:00Z", "2026-12-20T03:15:00Z", "2026-12-20T14:00:00Z"] {
        app.travel_to(at(time));
        s3_checks::check_due(&hub).await?;
    }
    http.assert_sent_count(2);
    app.travel_to(at("2026-12-21T02:00:00Z"));
    s3_checks::check_due(&hub).await?;
    http.assert_sent_count(4);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn the_backups_page_lists_every_service_with_data(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-19T12:00:00Z"));
    destination("garage", "10.213.7.2").await?;
    let project = project().await?;
    let wiki = service(&project, "Wiki").await?;
    let mut off = service(&project, "Off").await?;
    update!(off { backup_enabled: false }).await?;
    let mut bare = service(&project, "Bare").await?;
    update!(bare {
        compose: "services: {web: {image: nginx}}"
    })
    .await?;
    app.travel_to(at(NIGHT));
    backup(&wiki, "succeeded").await?;
    app.travel_to(at("2026-12-21T07:01:00Z"));

    let session = unlocked(&app).await?;
    let page = app.get("/backups").with_cookies_from(&session).await;
    let services = page.assert_ok().assert_inertia().prop("services").cloned().unwrap();
    let rows: Vec<_> = services
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["name"].as_str().unwrap(),
                row["report"]["standing"].as_str().unwrap(),
                row["needs_attention"].as_bool().unwrap(),
                row["good"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(rows, [("Off", "off", false, 0), ("Wiki", "missed", true, 1)]);

    let page = app
        .get(format!("/projects/{}", project.uuid))
        .with_cookies_from(&session)
        .await;
    let services = page.assert_ok().assert_inertia().prop("services").cloned().unwrap();
    let of = |name: &str| {
        let rows = services.as_array().unwrap();
        rows.iter().find(|row| row["name"] == name).unwrap()["backup"].clone()
    };
    assert_eq!(of("Wiki")["standing"], "missed");
    assert_eq!(of("Bare")["standing"], "nothing");
    assert_eq!(of("Off"), Value::Null);

    Ok(())
}

#[laravel::test(app = crate::hub_with_podman)]
async fn a_removed_service_takes_its_backups_along_only_when_asked(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    destination("garage", "10.213.7.2").await?;
    let project = project().await?;
    let remove = async |service: &Service, form: &[(&str, &str)]| -> laravel::Result<()> {
        app.delete(format!("/services/{}", service.uuid))
            .with_cookies_from(&session)
            .form(form.to_vec())
            .await
            .assert_redirect();
        until(async || Ok(Service::find(service.id).await?.is_none())).await
    };

    let http = client::fake();
    let kept = service(&project, "Kept").await?;
    backup(&kept, "succeeded").await?;
    let stored = app
        .get(format!("/services/{}", kept.uuid))
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .prop("backup_plan.stored")
        .cloned()
        .unwrap();
    assert_eq!(stored, json!({ "count": 1, "on": ["garage"] }));
    remove(&kept, &[]).await?;
    http.assert_nothing_sent();

    let gone = service(&project, "Gone").await?;
    let prefix = backup(&gone, "succeeded").await?.prefix;
    let other = service(&project, "Other").await?;
    backup(&other, "succeeded").await?;
    remove(&gone, &[("backups", "1")]).await?;
    let object = format!("{prefix}/{}_data.tar.gz", gone.app_name);
    let deleted = || {
        http.recorded()
            .iter()
            .filter(|(request, _)| request.method().as_str() == "DELETE")
            .map(|(request, _)| request.url().to_owned())
            .collect::<Vec<_>>()
    };
    until(async || Ok(!deleted().is_empty())).await?;
    assert_eq!(deleted().len(), 1);
    assert!(deleted()[0].contains(&object), "{:?}", deleted());

    Ok(())
}

#[laravel::test(app = crate::hub_with_podman)]
async fn backups_that_could_not_be_deleted_are_told_with_their_place(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    destination("garage", "10.213.7.2").await?;
    let wiki = service(&project().await?, "Wiki").await?;
    backup(&wiki, "succeeded").await?;
    let _http = client::fake().with("10.213.7.2*", client::failed_connection());

    app.delete(format!("/services/{}", wiki.uuid))
        .with_cookies_from(&session)
        .form([("forget", "1"), ("backups", "1")])
        .await
        .assert_redirect();
    until(async || Ok(!told().await?.is_empty())).await?;
    let notification = Notification::query().first().await?.expect("told");
    assert_eq!(notification.title, "Backups of Wiki were not all deleted");
    let body = notification.body.unwrap();
    assert!(body.contains(&format!("rizzy-hub/{}", wiki.app_name)) && body.contains("garage: "));

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_hub_that_restarts_still_deletes_the_backups_of_a_removed_service(_app: Application) -> laravel::Result<()> {
    let garage = destination("garage", "10.213.7.2").await?;
    let project = project().await?;
    let gone = service(&project, "Gone").await?;
    let failed = service(&project, "Failed").await?;
    let slow = service(&project, "Slow").await?;
    // The row of a service goes a moment after its removal has succeeded.
    let going = service(&project, "Going").await?;
    let stays = service(&project, "Stays").await?;
    let http = client::fake();
    for (service, status, finished_at) in [
        (&gone, "running", None),
        (&failed, "failed", Some(laravel::now().timestamp())),
        (&slow, "running", None),
        (&going, "succeeded", Some(laravel::now().timestamp())),
        (&stays, "succeeded", Some(laravel::now().timestamp() - 11.minutes())),
    ] {
        let removal = create!(Deployment {
            service: service,
            action: "remove",
            status,
            finished_at,
        })
        .await?;
        create!(BackupRemoval {
            service_id: service.id,
            deployment_id: Some(removal.id),
            service_name: &service.name,
            folder: "rizzy-hub/x",
            objects: Json(vec![Held {
                destination_id: garage.id,
                destination: "garage".to_owned(),
                keys: vec![format!("rizzy-hub/{}/data.tar.gz", service.name)],
            }]),
        })
        .await?;
    }
    gone.delete().await?;

    backup_removals::resume().await?;
    let deleted = || -> Vec<String> {
        let recorded = http.recorded();
        recorded.iter().map(|(request, _)| request.url().to_owned()).collect()
    };
    assert_eq!(deleted().len(), 1, "{:?}", deleted());
    assert!(deleted()[0].contains("Gone/data.tar.gz"));
    // The one whose removal failed keeps them, and those still at it wait, though not for ever.
    let left = async || BackupRemoval::query().pluck(BackupRemoval::service_name).await;
    assert_eq!(left().await?, ["Slow", "Going"]);

    going.delete().await?;
    backup_removals::resume().await?;
    assert_eq!(deleted().len(), 2, "{:?}", deleted());
    assert!(deleted()[1].contains("Going/data.tar.gz"));
    assert_eq!(left().await?, ["Slow"]);
    assert_eq!(told().await?, Vec::<String>::new());

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_destination_says_how_many_backups_it_alone_holds(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let garage = destination("garage", "10.213.7.2").await?;
    let wiki = service(&project().await?, "Wiki").await?;
    backup(&wiki, "succeeded").await?;
    let key = create!(RecoveryKey { recipient: "age1abc" }).await?;
    hub_backup(&key).await?;
    let mut b2 = destination("b2", "10.213.7.3").await?;
    update!(b2 { priority: 1 }).await?;
    backup(&wiki, "succeeded").await?;
    assert_eq!(garage.priority, 0);

    let page = app.get("/s3").with_cookies_from(&session).await;
    page.assert_ok()
        .assert_inertia()
        .equals("destinations.0.only_copies", 2)
        .equals("destinations.1.only_copies", 0);

    Ok(())
}
