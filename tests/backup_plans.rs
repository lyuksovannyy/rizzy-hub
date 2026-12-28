//! Who is backed up, when, and how many backups stay: the update to opt-in backups, the three
//! levels of settings, and what counts as a backup worth keeping. A stand-in for `podman` plays
//! the machine; every app has a folder of its own for it.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use app::config::backups::DEFAULTS;
use app::config::hub::Hub;
use app::models::{Backup, BackupCopy, Database, Deployment, Project, S3Destination, Server, Service, User};
use app::support::backup_identity::Repository;
use app::support::deploys::Action;
use app::support::{backups, databases, deploys, health_watch};
use hub_ops::host::{ContainerSample, Sample};
use laravel::db::{self, col, values};
use laravel::foundation::ApplicationBuilder;
use laravel::http::client;
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::tz::TimeZone;
use serde_json::Value;

mod fake_ssh;

use fake_ssh::FakeServer;

const COMPOSE: &str = "services:\n  db:\n    image: docker.io/library/mariadb:11\n    volumes: ['data:/var/lib/mysql']\nvolumes:\n  data:\n";

/// `ps`, `volume-names` and `volumes` beside it are its answers, a volume named in `gone` isn't
/// there, a line in `fail` makes that command fail, and `calls` collects them all.
const PODMAN: &str = r#"#!/bin/sh
here=$(dirname "$0")
echo "$*" >> "$here/calls"
if grep -qxF -- "$*" "$here/fail" 2>/dev/null; then
    echo "Error: refused by the test" >&2
    exit 125
fi
case "$*" in
    stop\ *) sed -i "s/\(\[\"$2\"\][^}]*\"State\":\"\)[a-z]*/\1exited/" "$here/ps" ;;
    ps\ *rizzy.helper*) ;;
    ps\ *) cat "$here/ps" 2>/dev/null || echo '[]' ;;
    volume\ ls\ *) cat "$here/volume-names" 2>/dev/null ;;
    volume\ inspect\ *)
        if grep -qxF -- "$3" "$here/gone" 2>/dev/null; then
            echo "Error: no such volume $3" >&2
            exit 125
        fi
        cat "$here/volumes" 2>/dev/null || echo "[{\"Name\":\"$3\",\"Driver\":\"local\",\"Labels\":{}}]" ;;
    exec\ *) echo dump ;;
    *\ --create\ *) echo archive ;;
esac
exit 0
"#;

static SCRIPT: LazyLock<PathBuf> = LazyLock::new(|| {
    use std::os::unix::fs::PermissionsExt;

    let dir = std::env::temp_dir().join(format!("rizzy-plans-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("podman");
    std::fs::write(&script, PODMAN).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    script
});

fn hub() -> Application {
    with_podman(app::testing::configure()).create()
}

/// With a database file of its own. A migration changes a table by building it anew, which SQLite
/// only does outside a transaction, and `hub` runs a whole test in one.
fn hub_with_a_file() -> Application {
    let file = folder().join("hub.sqlite");
    let url = format!("sqlite://{}?mode=rwc", file.display());

    with_podman(app::testing::without_refresh())
        .with_envs([("DB_CONNECTION", "sqlite"), ("DATABASE_URL", &url)])
        .create()
}

fn folder() -> PathBuf {
    static FOLDERS: AtomicU32 = AtomicU32::new(0);

    let dir = SCRIPT.with_file_name(FOLDERS.fetch_add(1, Ordering::Relaxed).to_string());
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn with_podman(app: ApplicationBuilder) -> ApplicationBuilder {
    let dir = folder();
    std::os::unix::fs::symlink(&*SCRIPT, dir.join("podman")).unwrap();

    app.with_env("HUB_PODMAN", dir.join("podman").to_string_lossy())
        .with_env("HUB_DATA_DIR", dir.join("data").to_string_lossy())
}

fn section(app: &Application) -> Hub {
    app.config().section::<Hub>().clone()
}

/// The folder of this app's `podman`.
fn machine(app: &Application) -> PathBuf {
    Path::new(&section(app).podman).parent().unwrap().to_owned()
}

fn calls(app: &Application) -> Vec<String> {
    std::fs::read_to_string(machine(app).join("calls"))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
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

    Ok(app
        .post("/unlock")
        .with_cookies_from(&login)
        .form([("password", "correct-horse")])
        .await)
}

async fn project() -> laravel::Result<Project> {
    create!(Project { name: "Lab" }).await
}

async fn service(project: &Project, name: &str) -> laravel::Result<Service> {
    create!(Service {
        project: project,
        name,
        app_name: Service::app_name_for(name),
        compose: COMPOSE,
        status: "running",
        backup_enabled: true,
    })
    .await
}

async fn destination(name: &str) -> laravel::Result<S3Destination> {
    create!(S3Destination {
        name,
        endpoint: "http://10.213.7.2:3900",
        region: "garage",
        bucket: "backups",
        access_key: "GK123",
        secret_key: "secret",
        path_style: true,
    })
    .await
}

/// A finished backup; a good one is held by every destination.
async fn backup(service: &Service, trigger: &str, status: &str) -> laravel::Result<Backup> {
    let mut backup = backups::create(service, trigger).await?;
    update!(backup {
        status,
        volumes: Some(format!("{}_data", service.app_name)),
    })
    .await?;
    update!(BackupCopy::query().filter(BackupCopy::backup_id.eq(backup.id)) { status }).await?;

    Ok(backup)
}

async fn back_up(app: &Application, service: &Service) -> laravel::Result<Backup> {
    let backup = backups::create(service, "manual").await?;
    backups::run(backup.id, section(app)).await?;
    let backup = Backup::find_or_fail(backup.id).await?;
    assert_eq!(backup.status, "succeeded", "{:?}", backup.log);

    Ok(backup)
}

async fn backups_of(service: &Service) -> laravel::Result<Vec<u64>> {
    Backup::query()
        .filter(Backup::service_id.eq(service.id))
        .order_by(Backup::id.asc())
        .pluck(Backup::id)
        .await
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

fn at(time: &str) -> Timestamp {
    time.parse().unwrap()
}

/// Takes the database back to before backups were opt-in.
async fn before_the_update() -> laravel::Result<()> {
    let connection = db::default_connection()?;
    connection
        .schema()
        .alter("services", |t| {
            t.drop_column(["backup_enabled", "backup_inherits", "backup_enabled_at"]);
        })
        .await?;
    connection
        .schema()
        .alter("services", |t| {
            t.integer("backup_keep").default(7).change();
        })
        .await?;
    connection
        .schema()
        .alter("projects", |t| {
            t.drop_column(["backup_enabled", "backup_schedule", "backup_hour", "backup_keep"]);
        })
        .await
}

async fn migrate_again(app: &Application) -> laravel::Result<()> {
    let forgotten = db::table("migrations")
        .filter(col("migration").like("2026_12_28_5000%"))
        .delete()
        .await?;
    assert_eq!(forgotten, 4);
    app.command("migrate --force").await.assert_successful();

    Ok(())
}

/// How a service was set up before the update, and what the update must make of it.
struct Case {
    name: &'static str,
    schedule: &'static str,
    keep: i64,
    backups: &'static [&'static str],
    enabled: bool,
    inherits: bool,
    schedule_after: &'static str,
}

const CASES: [Case; 9] = {
    const fn case(
        name: &'static str,
        (schedule, keep, backups): (&'static str, i64, &'static [&'static str]),
        (enabled, inherits, schedule_after): (bool, bool, &'static str),
    ) -> Case {
        Case {
            name,
            schedule,
            keep,
            backups,
            enabled,
            inherits,
            schedule_after,
        }
    }

    [
        case(
            "backed up nightly",
            ("daily", 7, &["succeeded"]),
            (true, false, "daily"),
        ),
        case(
            "weekly, last one failed",
            ("weekly", 14, &["succeeded", "failed"]),
            (true, false, "weekly"),
        ),
        case(
            "by hand, schedule off",
            ("off", 7, &["succeeded"]),
            (false, false, "daily"),
        ),
        case("off with a number of its own", ("off", 5, &[]), (false, false, "daily")),
        case("never worked", ("daily", 7, &["failed"]), (false, true, "daily")),
        case(
            "never worked, own number",
            ("weekly", 30, &["failed"]),
            (false, false, "weekly"),
        ),
        case("untouched", ("daily", 7, &[]), (false, true, "daily")),
        case("weekly, no backup yet", ("weekly", 7, &[]), (false, true, "weekly")),
        case("off and empty", ("off", 7, &[]), (false, true, "daily")),
    ]
};

async fn updated_twice(app: &Application) -> laravel::Result<()> {
    let project = project().await?;
    destination("garage").await?;
    let mut services = Vec::new();
    for case in &CASES {
        let mut service = service(&project, case.name).await?;
        update!(service {
            backup_schedule: case.schedule,
            backup_keep: case.keep,
            backup_hour: 1,
        })
        .await?;
        for status in case.backups {
            backup(&service, "manual", status).await?;
        }
        services.push(service);
    }
    before_the_update().await?;
    app.command("hub:backup-plans")
        .await
        .assert_successful()
        .assert_output_contains("backed up nightly");
    let changed = db::table("services").pluck::<Timestamp>("updated_at").await?;

    migrate_again(app).await?;

    for (case, service) in CASES.iter().zip(&services) {
        let now = Service::find_or_fail(service.id).await?;
        assert_eq!(now.backup_enabled, case.enabled, "{}", case.name);
        assert_eq!(now.backup_inherits, case.inherits, "{}", case.name);
        assert_eq!(now.backup_enabled_at.is_some(), case.enabled, "{}", case.name);
        assert_eq!(now.backup_schedule, case.schedule_after, "{}", case.name);
        assert_eq!((now.backup_keep, now.backup_hour), (case.keep, 1), "{}", case.name);
        assert_eq!(backups_of(service).await?.len(), case.backups.len(), "{}", case.name);
    }
    assert_eq!(db::table("services").pluck::<Timestamp>("updated_at").await?, changed);
    let lab = Project::find_or_fail(project.id).await?;
    assert_eq!(
        (lab.backup_enabled, lab.backup_schedule.as_str()),
        (DEFAULTS.enabled, DEFAULTS.schedule)
    );
    assert_eq!((lab.backup_hour, lab.backup_keep), (DEFAULTS.hour, DEFAULTS.keep));
    let new = create!(Service {
        project: &project,
        name: "New",
        app_name: "new-ab12cd",
        compose: COMPOSE,
    })
    .await?;
    assert_eq!(
        (new.backup_enabled, new.backup_inherits, new.backup_keep),
        (false, true, 3)
    );

    // By the second time somebody has switched one off and another one on.
    let choose = async |place: usize, enabled: bool| {
        db::table("services")
            .filter(col("id").eq(services[place].id))
            .update(values! { backup_enabled: enabled, backup_inherits: true, backup_schedule: "weekly" })
            .await
    };
    choose(0, false).await?;
    choose(6, true).await?;
    migrate_again(app).await?;
    for (place, enabled) in [(0, false), (6, true)] {
        let kept = Service::find_or_fail(services[place].id).await?;
        assert_eq!(
            (kept.backup_enabled, kept.backup_inherits, kept.backup_schedule.as_str()),
            (enabled, true, "weekly")
        );
    }
    app.command("hub:backup-plans")
        .await
        .assert_successful()
        .assert_output_contains("backed up nightly");

    Ok(())
}

#[laravel::test(app = crate::hub_with_a_file)]
async fn the_update_leaves_on_what_is_backed_up_and_switches_off_the_rest(app: Application) -> laravel::Result<()> {
    app.command("migrate --force").await.assert_successful();

    updated_twice(&app).await
}

fn app_on_mariadb() -> Application {
    let url = std::env::var("RIZZY_TEST_MARIADB").expect("RIZZY_TEST_MARIADB is mariadb://user:password@host:port/db");

    app::testing::without_refresh()
        .with_envs([("DB_CONNECTION", "mariadb"), ("DATABASE_URL", &url)])
        .create()
}

/// Needs an empty database: `RIZZY_TEST_MARIADB=mariadb://… cargo test --test backup_plans -- --ignored`.
#[laravel::test(app = app_on_mariadb)]
#[ignore = "needs a MariaDB"]
async fn the_update_does_the_same_on_mariadb(app: Application) -> laravel::Result<()> {
    app.command("migrate --force").await.assert_successful();

    updated_twice(&app).await
}

#[laravel::test(app = crate::hub_with_a_file)]
async fn seven_backups_made_by_hand_survive_the_update(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    app.command("migrate --force").await.assert_successful();
    let project = project().await?;
    destination("garage").await?;
    let mut service = service(&project, "Wiki").await?;
    update!(service {
        backup_schedule: "off",
        backup_keep: 7
    })
    .await?;
    let mut made = Vec::new();
    for _ in 0..7 {
        made.push(backup(&service, "manual", "succeeded").await?.id);
    }
    before_the_update().await?;
    migrate_again(&app).await?;
    assert_eq!(backups_of(&service).await?, made);

    let service = Service::find_or_fail(service.id).await?;
    assert!(!service.backup_enabled);
    made.push(back_up(&app, &service).await?.id);

    // It kept seven before the update too, so the eighth takes the place of the oldest alone.
    assert_eq!(backups_of(&service).await?, made[1..]);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_service_starts_as_its_project_says_whoever_makes_it(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let vps = create!(Server {
        name: "vps",
        host: "127.0.0.1",
        port: 1,
        username: "podman",
        public_key: "",
        wg_address: Some("10.213.7.1"),
    })
    .await?;
    app.post("/projects")
        .with_cookies_from(&session)
        .form([("name", "Lab")])
        .await
        .assert_redirect();
    let make = async |name: &str| {
        let lab = Project::query()
            .filter(Project::name.eq("Lab"))
            .first()
            .await?
            .expect("a project");
        app.post(format!("/projects/{}/services", lab.uuid))
            .with_cookies_from(&session)
            .form([("name", name), ("server", "local"), ("compose", COMPOSE)])
            .await
            .assert_redirect();
        Service::query().order_by(Service::id.desc()).first().await
    };
    let install = async |path: String| {
        app.post(path)
            .with_cookies_from(&session)
            .form([("server", vps.uuid.to_string())])
            .await
            .assert_redirect();
        Service::query().order_by(Service::id.desc()).first().await
    };

    let off = [
        make("Wiki").await?,
        install("/apps/forgejo/installs".into()).await?,
        install(format!("/ai/servers/{}/instance", vps.uuid)).await?,
    ];
    for service in off {
        let service = service.expect("made");
        assert!(!service.backup_enabled, "{}", service.name);
        assert!(service.backup_inherits, "{}", service.name);
        assert_eq!(service.backup_enabled_at, None, "{}", service.name);
    }
    assert_eq!(Service::query().count().await?, 3);
    for project in Project::query().get().await? {
        assert_eq!(project.backup_enabled, DEFAULTS.enabled, "{}", project.name);
        assert_eq!(project.backup_schedule, DEFAULTS.schedule, "{}", project.name);
        assert_eq!(
            (project.backup_hour, project.backup_keep),
            (DEFAULTS.hour, DEFAULTS.keep),
            "{}",
            project.name
        );
        app.put(format!("/projects/{}/backup-settings", project.uuid))
            .with_cookies_from(&session)
            .from("/projects")
            .form([("enabled", "1"), ("schedule", "weekly"), ("hour", "4"), ("keep", "9")])
            .await
            .assert_redirect_to("/projects");
    }
    assert_eq!(
        Service::query()
            .filter(Service::backup_enabled.eq(true))
            .count()
            .await?,
        0,
        "those that exist keep their own choice"
    );

    let on = [make("Notes").await?, install("/apps/grafana/installs".into()).await?];
    for service in on {
        let service = service.expect("made");
        assert!(service.backup_enabled && service.backup_inherits, "{}", service.name);
        assert!(service.backup_enabled_at.is_some(), "{}", service.name);
        assert_eq!(
            (
                service.backup_schedule.as_str(),
                service.backup_hour,
                service.backup_keep
            ),
            ("weekly", 4, 9),
            "its own settings start as a copy: {}",
            service.name
        );
    }
    app.delete(format!("/ai/servers/{}/instance", vps.uuid))
        .with_cookies_from(&session)
        .await;

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_service_follows_its_project_until_it_has_settings_of_its_own(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let utc = TimeZone::UTC;
    let session = unlocked(&app).await?;
    let mut project = project().await?;
    destination("garage").await?;
    let wiki = service(&project, "Wiki").await?;
    let page = format!("/services/{}", wiki.uuid);
    let save = async |fields: Vec<(&str, &str)>| {
        app.put(format!("{page}/backup-schedule"))
            .with_cookies_from(&session)
            .from(&page)
            .form(fields)
            .await
    };

    app.travel_to(at("2026-12-13T14:30:00Z"));
    assert!(backups::due(&utc).await?.is_empty());
    update!(project { backup_hour: 14 }).await?;
    assert_eq!(
        backups::due(&utc).await?.len(),
        1,
        "the hour of the project counts at once"
    );
    for _ in 0..4 {
        backup(&wiki, "manual", "succeeded").await?;
    }
    backups::prune(&wiki).await?;
    assert_eq!(backups_of(&wiki).await?.len(), 3, "and so does its number");
    update!(project { backup_keep: 2 }).await?;

    save(vec![
        ("enabled", "1"),
        ("inherits", "0"),
        ("schedule", "weekly"),
        ("hour", "1"),
        ("keep", "3"),
    ])
    .await
    .assert_redirect_to(&page);
    backups::prune(&wiki).await?;
    assert_eq!(backups_of(&wiki).await?.len(), 3);
    let latest = Backup::latest_restorable(wiki.id).await?.expect("three are left");
    app.get(&page)
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals("backup_plan.enabled", true)
        .equals("backup_plan.inherits", false)
        .equals("backup_plan.schedule", "weekly")
        .equals("backup_plan.hour", 1)
        .equals("backup_plan.keep", 3)
        .equals("backup_plan.kept", 3)
        .equals(
            "backup_plan.project",
            json!({ "schedule": "daily", "hour": 14, "keep": 2 }),
        )
        .equals("backup_plan.own", json!({ "schedule": "weekly", "hour": 1, "keep": 3 }))
        .equals("backup_plan.nothing", Value::Null)
        .equals(
            "backup_plan.latest",
            json!({ "uuid": latest.uuid, "created_at": latest.created_at }),
        )
        .missing("service.backup_keep");
    app.get(format!("/projects/{}", project.uuid))
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals("services.0.backup_schedule", "weekly")
        .equals("backup_followers", json!([]));

    // Back to the project's: its own three are kept for another change of mind.
    save(vec![("enabled", "0"), ("inherits", "1")])
        .await
        .assert_redirect_to(&page);
    let saved = Service::find_or_fail(wiki.id).await?;
    assert_eq!((saved.backup_enabled, saved.backup_enabled_at), (false, None));
    assert_eq!(
        (saved.backup_schedule.as_str(), saved.backup_hour, saved.backup_keep),
        ("weekly", 1, 3)
    );
    app.get(&page)
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals("backup_plan.keep", 2)
        .equals("backup_plan.own", json!({ "schedule": "weekly", "hour": 1, "keep": 3 }));
    app.get(format!("/projects/{}", project.uuid))
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals("services.0.backup_schedule", "off")
        .equals("backup_followers", json!([3]));

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn incomplete_backup_settings_change_nothing(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let project = project().await?;
    let wiki = service(&project, "Wiki").await?;
    let page = format!("/services/{}", wiki.uuid);
    let of_service = format!("{page}/backup-schedule");
    let of_project = format!("/projects/{}/backup-settings", project.uuid);

    for (path, fields, errors) in [
        // One that forgets to say so must not switch backups off.
        (&of_service, vec![("inherits", "1")], vec!["enabled"]),
        (
            &of_service,
            vec![("enabled", "1"), ("inherits", "0")],
            vec!["schedule", "hour", "keep"],
        ),
        (
            &of_service,
            vec![
                ("enabled", "1"),
                ("inherits", "0"),
                ("schedule", "off"),
                ("hour", "24"),
                ("keep", "0"),
            ],
            vec!["schedule", "hour", "keep"],
        ),
        (
            &of_project,
            vec![("enabled", "1"), ("schedule", "off"), ("hour", "3"), ("keep", "366")],
            vec!["schedule", "keep"],
        ),
    ] {
        app.put(path)
            .with_cookies_from(&session)
            .from(&page)
            .form(fields)
            .await
            .assert_redirect_back_with_errors(&errors);
    }
    assert!(Service::find_or_fail(wiki.id).await?.backup_enabled);
    assert!(!Project::find_or_fail(project.id).await?.backup_enabled);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn saving_backup_settings_leaves_a_dead_service_down(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let project = project().await?;
    let nas = create!(Server {
        name: "nas",
        host: "127.0.0.1",
        port: 1,
        username: "podman",
        public_key: "",
        status: "ready",
    })
    .await?;
    let mut wiki = service(&project, "Wiki").await?;
    update!(wiki {
        server_id: Some(nas.id)
    })
    .await?;
    let page = format!("/services/{}", wiki.uuid);
    // The first visit gives a service its .internal name, which counts as a change of what runs...
    app.get(&page).with_cookies_from(&session).await.assert_ok();
    let wiki = Service::find_or_fail(wiki.id).await?;
    let ended = ContainerSample {
        name: format!("{}-db", wiki.app_name),
        state: "exited".into(),
        exit_code: 1,
        restart_policy: "always".into(),
        stack: Some(wiki.app_name.clone()),
        ..ContainerSample::default()
    };
    let seen = Sample {
        cpu_percent: None,
        memory: None,
        disk: None,
        containers: Ok(vec![ended]),
    };
    let engine = laravel::config().section::<Hub>().containers();
    health_watch::record(Some(nas), &engine, Ok(seen), laravel::now().timestamp()).await?;
    app.travel(1.minutes());

    app.put(format!("{page}/backup-schedule"))
        .with_cookies_from(&session)
        .from(&page)
        .form([("enabled", "0"), ("inherits", "1")])
        .await
        .assert_redirect_to(&page);

    assert_eq!(Service::find_or_fail(wiki.id).await?.updated_at, wiki.updated_at);
    app.get(&page)
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals("backup_plan.enabled", false)
        .equals("service.status", "down");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn the_nightly_run_skips_a_service_switched_off_since_it_began(_app: Application) -> laravel::Result<()> {
    let project = project().await?;
    let mut wiki = service(&project, "Wiki").await?;
    let listed = wiki.clone();
    update!(wiki { backup_enabled: false }).await?;

    assert!(backups::claim(&listed, "schedule").await?.is_none());
    assert!(backups::claim(&listed, "manual").await?.is_some());

    Ok(())
}

/// A deploy that failed leaves the version before it running, with a saved file nobody deployed.
#[laravel::test(app = crate::hub)]
async fn a_service_whose_redeploy_failed_is_still_due_and_backed_up_as_it_runs(
    app: Application,
) -> laravel::Result<()> {
    let _http = client::fake();
    app.travel_to(at("2026-12-13T03:30:00Z"));
    let project = project().await?;
    destination("garage").await?;
    let mut wiki = service(&project, "Wiki").await?;
    for (status, compose, changed) in [
        ("succeeded", COMPOSE, true),
        ("failed", "services: {web: {image: nginx}}", false),
    ] {
        create!(Deployment {
            service: &wiki,
            action: "deploy",
            status,
            compose: Some(compose),
            changed: Some(changed),
        })
        .await?;
    }
    update!(wiki {
        compose: "services: {web: {image: nginx}}"
    })
    .await?;

    let due = backups::due(&TimeZone::UTC).await?;
    assert_eq!(due.len(), 1);
    let backup = back_up(&app, &due[0]).await?;
    assert_eq!(backup.volume_names(), [format!("{}_data", wiki.app_name)]);

    Ok(())
}

async fn finished(service: &Service, action: &str, compose: Option<String>) -> laravel::Result<Deployment> {
    create!(Deployment {
        service,
        action,
        status: "succeeded",
        compose,
    })
    .await
}

#[laravel::test(app = crate::hub)]
async fn a_stopped_service_is_backed_up_as_it_last_ran(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let session = unlocked(&app).await?;
    let project = project().await?;
    destination("garage").await?;
    let mut wiki = service(&project, "Wiki").await?;
    let data = format!("{}_data", wiki.app_name);
    finished(&wiki, "deploy", Some(COMPOSE.into())).await?;
    update!(wiki {
        compose: "services: {web: {image: nginx}}",
        status: "stopped",
    })
    .await?;
    finished(&wiki, "stop", None).await?;

    app.get(format!("/services/{}", wiki.uuid))
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals("backup_plan.nothing", json!(null));
    assert_eq!(back_up(&app, &wiki).await?.volume_names(), [data.as_str()]);

    // What a restore brought back goes with the saved file, which the deploy after it runs.
    finished(&wiki, "restore", None).await?;
    app.get(format!("/services/{}", wiki.uuid))
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals(
            "backup_plan.nothing",
            "This service declares no named volumes, so there is nothing to back up.",
        );

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_volume_that_is_not_there_fails_the_backup_and_pushes_nothing_out(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let project = project().await?;
    destination("garage").await?;
    let mut wiki = service(&project, "Wiki").await?;
    update!(wiki {
        backup_inherits: false,
        backup_keep: 1
    })
    .await?;
    let good = backup(&wiki, "manual", "succeeded").await?;
    let data = format!("{}_data", wiki.app_name);
    std::fs::write(machine(&app).join("gone"), format!("{data}\n"))?;

    let backup = backups::create(&wiki, "manual").await?;
    backups::run(backup.id, section(&app)).await?;

    let backup = Backup::find_or_fail(backup.id).await?;
    assert_eq!(backup.status, "failed");
    let log = backup.log.unwrap_or_default();
    assert!(log.contains(&format!("The machine has no volume {data}")), "{log}");
    assert!(Backup::find(good.id).await?.is_some());
    // An engine that is asked to copy it would make it.
    assert!(!calls(&app).iter().any(|call| call.contains(" --create ")));

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_backup_names_the_repository_that_was_deployed(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let project = project().await?;
    destination("garage").await?;
    let mut wiki = service(&project, "Wiki").await?;
    let named = async |wiki: &Service| -> laravel::Result<Option<(String, Option<String>)>> {
        let backup = back_up(&app, wiki).await?;
        let git = backup.identity.expect("identity").0.git;
        Ok(git.map(|git| (git.url, git.commit)))
    };
    let of = |name: &str| format!("https://git.home.test/{name}.git");
    let one = Some((of("one"), Some("1111".to_owned())));

    // A file written by hand, with a repository chosen since.
    finished(&wiki, "deploy", Some(COMPOSE.into())).await?;
    update!(wiki {
        git_url: Some(of("one")),
        branch: Some("main"),
        compose_path: Some("compose.yaml"),
        commit: Some("1111"),
    })
    .await?;
    assert_eq!(named(&wiki).await?, None);

    // Deployed from it before the hub noted where a deploy came from.
    let mut deployed = finished(&wiki, "deploy", Some(COMPOSE.into())).await?;
    update!(deployed { commit: Some("1111") }).await?;
    assert_eq!(named(&wiki).await?, one);
    let source = Repository::of(&wiki).await?.map(db::Json);
    update!(wiki {
        git_url: Some(of("two")),
        commit: Some("2222")
    })
    .await?;
    assert_eq!(named(&wiki).await?, None, "better none than the wrong one");

    update!(deployed { git_source: source }).await?;
    assert_eq!(named(&wiki).await?, one);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn an_engine_without_a_dump_does_not_fail_the_backup(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let project = project().await?;
    destination("garage").await?;
    let mut cache = service(&project, "Cache").await?;
    update!(cache { compose: "services:\n  redis:\n    image: docker.io/library/redis:8\n    volumes: ['data:/data']\nvolumes:\n  data:\n" }).await?;
    databases::adopt_detected(&cache).await?;
    assert_eq!(Database::query().count().await?, 1);

    let backup = back_up(&app, &cache).await?;

    assert!(backup.dump_names().is_empty());
    assert!(
        backup
            .log
            .unwrap_or_default()
            .contains("▸ redis is copied with its volume")
    );

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_saved_engine_counts_for_dumps_only_once_it_is_deployed(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let project = project().await?;
    destination("garage").await?;
    let mut wiki = service(&project, "Wiki").await?;
    databases::adopt_detected(&wiki).await?;
    let found = async || Database::query().first_or_fail().await;
    let deployed = async |compose: String| {
        create!(Deployment {
            service: &wiki,
            action: "deploy",
            status: "succeeded",
            compose: Some(compose),
        })
        .await
    };
    deployed(COMPOSE.to_owned()).await?;

    // Neither the one without a dump nor the one with another tool is there yet.
    let edited = |image: &str| COMPOSE.replace("docker.io/library/mariadb:11", image);
    for image in ["redis:8.4.0", "postgres:18.1"] {
        update!(Service::query().filter(Service::id.eq(wiki.id)) { compose: edited(image) }).await?;
        databases::adopt_detected(&Service::find_or_fail(wiki.id).await?).await?;
        let database = found().await?;
        assert_eq!(
            (database.engine.as_str(), database.version.as_deref()),
            ("mariadb", Some("11"))
        );

        let backup = back_up(&app, &Service::find_or_fail(wiki.id).await?).await?;
        assert_eq!(backup.dump_names(), ["db.sql"]);
        let kept = &backup.identity.as_ref().expect("identity").0.databases[0];
        assert_eq!((kept.engine.as_str(), kept.version.as_deref()), ("mariadb", Some("11")));
    }

    deployed(edited("postgres:18.1")).await?;
    wiki.refresh().await?;
    databases::follow_running(&wiki).await?;
    let database = found().await?;
    assert_eq!(
        (database.engine.as_str(), database.version.as_deref()),
        ("postgres", Some("18.1"))
    );

    Ok(())
}

/// Its row outlives the service, but nothing is missing from the backup.
#[laravel::test(app = crate::hub)]
async fn a_database_that_left_the_compose_file_is_not_mentioned(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    destination("garage").await?;
    let mut wiki = service(&project().await?, "Wiki").await?;
    databases::adopt_detected(&wiki).await?;
    let web = "services:\n  web:\n    image: nginx:1\n    volumes: ['data:/data']\nvolumes:\n  data:\n";
    finished(&wiki, "deploy", Some(web.to_owned())).await?;

    let log = back_up(&app, &wiki).await?.log.unwrap_or_default();
    assert!(log.contains("▸ db is not deployed"), "it is only saved: {log}");
    update!(wiki { compose: web }).await?;
    let log = back_up(&app, &wiki).await?.log.unwrap_or_default();
    assert!(!log.contains("▸ db"), "{log}");
    assert_eq!(Database::query().count().await?, 1);

    Ok(())
}

const PULL: &str = "pull --quiet docker.io/library/debian:trixie-slim";

/// Fetching it takes as long as the registry likes, and the service is down from the first stop on.
#[laravel::test(app = crate::hub)]
async fn the_helper_image_is_there_before_a_backup_stops_anything(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    destination("garage").await?;
    let wiki = service(&project().await?, "Wiki").await?;
    let db = format!("{}-db", wiki.app_name);
    let ps = json!([{ "Id": "1", "Names": [db], "Image": "mariadb", "State": "running" }]);
    std::fs::write(machine(&app).join("ps"), ps.to_string())?;

    std::fs::write(machine(&app).join("fail"), format!("{PULL}\n"))?;
    let backup = backups::create(&wiki, "schedule").await?;
    backups::run(backup.id, section(&app)).await?;
    let backup = Backup::find_or_fail(backup.id).await?;
    let log = backup.log.unwrap_or_default();
    assert_eq!(backup.status, "failed");
    assert!(
        log.contains("This machine has no helper image to copy volumes with"),
        "{log}"
    );
    assert!(
        !calls(&app).iter().any(|call| call.starts_with("stop ")),
        "{:?}",
        calls(&app)
    );

    std::fs::remove_file(machine(&app).join("fail"))?;
    std::fs::remove_file(machine(&app).join("calls"))?;
    back_up(&app, &wiki).await?;
    let calls = calls(&app);
    let place = |start: &str| calls.iter().position(|call| call.starts_with(start));
    assert!(place(PULL).is_some() && place(PULL) < place("stop "), "{calls:?}");

    Ok(())
}

/// `podman volume export` takes the folders of a restore that was cut off along, and `.rizzy-old` may
/// hold the only copy of the files from before it. One that succeeded can leave that folder too.
#[laravel::test(app = crate::hub)]
async fn a_podman_server_leaves_out_what_a_restore_left(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    destination("garage").await?;
    let project = project().await?;
    for (host, runtime, last_restore, keeps_old, has_image, by_tar) in [
        ("plain.test", "podman", None, false, false, false),
        ("restored.test", "podman", Some("succeeded"), false, true, false),
        ("kept.test", "podman", Some("succeeded"), true, true, true),
        ("left.test", "podman", Some("failed"), false, true, true),
        ("offline.test", "podman", Some("failed"), false, false, false),
        ("docker.test", "docker", None, false, true, true),
    ] {
        let ssh = FakeServer::new(host);
        let server = create!(Server {
            name: host,
            host,
            runtime,
            username: "podman",
            public_key: "ssh-ed25519 test",
        })
        .await?;
        let mut wiki = service(&project, "Wiki").await?;
        update!(wiki {
            server_id: Some(server.id)
        })
        .await?;
        if let Some(status) = last_restore {
            create!(Deployment {
                service: &wiki,
                action: "restore",
                status,
            })
            .await?;
        }
        if keeps_old {
            ssh.keeps_old_files();
        }
        if !has_image {
            ssh.fails_at("'pull'");
        }

        let backup = back_up(&app, &wiki).await?;

        let commands = ssh.commands();
        assert_eq!(commands.contains("'volume' 'export'"), !by_tar, "{host}: {commands}");
        assert_eq!(
            commands.contains("'--exclude=./.rizzy-old'"),
            by_tar,
            "{host}: {commands}"
        );
        assert_eq!(commands.contains("'pull'"), by_tar, "{host}: {commands}");
        let log = backup.log.unwrap_or_default();
        let warns = log.contains("! The archives may hold files an earlier restore left");
        assert_eq!(warns, last_restore == Some("failed") && !has_image, "{host}: {log}");
    }

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_backup_dumps_the_database_beside_a_redis(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let project = project().await?;
    destination("garage").await?;
    let mut wiki = service(&project, "Wiki").await?;
    let compose = COMPOSE.replace(
        "volumes:\n  data:",
        "  redis:\n    image: redis:8.4.0\n    volumes: ['cache:/data']\nvolumes:\n  cache:\n  data:",
    );
    update!(wiki { compose }).await?;
    databases::adopt_detected(&wiki).await?;

    let backup = back_up(&app, &wiki).await?;

    assert_eq!(backup.dump_names(), ["db.sql"]);
    assert_eq!(backup.volume_names().len(), 2);
    assert!(
        backup
            .log
            .unwrap_or_default()
            .contains("▸ redis is copied with its volume")
    );

    Ok(())
}

/// With a database of its own: what the hub does after a removal outlives the test, and would lock
/// the next one out of a shared one.
#[laravel::test(app = crate::hub_with_a_file)]
async fn removing_a_service_takes_a_volume_only_a_failed_deploy_made(app: Application) -> laravel::Result<()> {
    app.command("migrate --force").await.assert_successful();
    let project = project().await?;
    let mut wiki = service(&project, "Wiki").await?;
    let app_name = wiki.app_name.clone();
    let named = |volume: &str| format!("{app_name}_{volume}");
    create!(Deployment {
        service: &wiki,
        action: "deploy",
        status: "succeeded",
        compose: Some(COMPOSE.replace("data", "ran")),
    })
    .await?;
    // A file that can't be read hides nothing of what the machine has.
    update!(wiki { compose: "services: [" }).await?;
    let volumes = json!([
        { "Name": named("tried"), "Driver": "local", "Labels": { "rizzy.stack": app_name } },
        { "Name": "somebody-elses", "Driver": "local", "Labels": { "rizzy.stack": "other-ab12cd" } },
        { "Name": "unlabelled", "Driver": "local", "Labels": {} },
    ]);
    let names = format!("{}\nsomebody-elses\nunlabelled\n", named("tried"));
    std::fs::write(machine(&app).join("volume-names"), names)?;
    std::fs::write(machine(&app).join("volumes"), volumes.to_string())?;

    deploys::start(&wiki, Action::Remove { volumes: true }, section(&app)).await?;
    until(async || Ok(Service::find(wiki.id).await?.is_none())).await?;

    let removed: Vec<String> = calls(&app)
        .into_iter()
        .filter(|call| call.starts_with("volume rm "))
        .collect();
    assert_eq!(
        removed,
        [
            format!("volume rm {}", named("ran")),
            format!("volume rm {}", named("tried"))
        ]
    );

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_container_that_stays_down_makes_a_good_backup_partial(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let session = unlocked(&app).await?;
    let project = project().await?;
    destination("garage").await?;
    let wiki = service(&project, "Wiki").await?;
    let db = format!("{}-db", wiki.app_name);
    let containers = json!([{ "Id": "1", "Names": [db], "Image": "mariadb", "State": "running" }]);
    std::fs::write(machine(&app).join("ps"), containers.to_string())?;
    std::fs::write(machine(&app).join("fail"), format!("start {db}\n"))?;

    let backup = back_up(&app, &wiki).await?;

    let left = backup.left.expect("what it left out");
    assert!(left.starts_with(&format!("{db} did not start again")), "{left}");
    for (filter, count) in [("partial", 1), ("succeeded", 0)] {
        app.get(format!("/services/{}?service-backups.f.status={filter}", wiki.uuid))
            .with_cookies_from(&session)
            .await
            .assert_inertia()
            .equals("backups.total", count);
    }
    app.get(format!("/services/{}", wiki.uuid))
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals("backups.rows.0.status", "partial")
        .equals("backups.rows.0.reason", left.as_str())
        .equals("backups.rows.0.left", json!([left]));

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_backup_whose_copies_are_gone_counts_for_nothing(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let session = unlocked(&app).await?;
    let project = project().await?;
    let garage = destination("garage").await?;
    let wiki = service(&project, "Wiki").await?;
    let kept = backup(&wiki, "manual", "succeeded").await?;
    let mut lost = Vec::new();
    for _ in 0..3 {
        let backup = backup(&wiki, "manual", "succeeded").await?;
        BackupCopy::query()
            .filter(BackupCopy::backup_id.eq(backup.id))
            .filter(BackupCopy::s3_destination_id.eq(garage.id))
            .delete()
            .await?;
        lost.push(backup.id);
    }

    backups::prune(&wiki).await?;

    assert!(
        Backup::find(kept.id).await?.is_some(),
        "three empty ones don't push it out"
    );
    assert_eq!(
        Backup::latest_restorable(wiki.id).await?.map(|backup| backup.id),
        Some(kept.id)
    );
    app.get(format!("/services/{}?service-backups.f.status=missing", wiki.uuid))
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals("backups.total", 3)
        .equals("backups.rows.0.status", "missing")
        .equals("backup_plan.kept", 1);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn an_uploaded_backup_is_neither_counted_nor_deleted(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    app.travel_to(at("2026-12-13T03:30:00Z"));
    let project = project().await?;
    destination("garage").await?;
    let wiki = service(&project, "Wiki").await?;
    let uploaded = backup(&wiki, "upload", "succeeded").await?;
    assert!(Backup::latest_restorable(wiki.id).await?.is_none());
    assert_eq!(
        backups::due(&TimeZone::UTC).await?.len(),
        1,
        "it is no attempt of tonight"
    );
    let mut made = Vec::new();
    for _ in 0..4 {
        made.push(backup(&wiki, "schedule", "succeeded").await?.id);
    }
    let last = backup(&wiki, "upload", "succeeded").await?;

    backups::prune(&wiki).await?;

    assert_eq!(
        backups_of(&wiki).await?,
        [uploaded.id, made[1], made[2], made[3], last.id]
    );
    assert!(backups::due(&TimeZone::UTC).await?.is_empty());

    Ok(())
}
