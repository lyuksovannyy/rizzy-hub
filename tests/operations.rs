//! Backups and restores against a stand-in for `podman`, so what happens on the way (a stop
//! that fails, a page opened halfway) can be arranged. This file's tests run in their own
//! process, and every app in it is told where the stand-in is.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::time::Duration;

use app::config::hub::Hub;
use app::events::{OperationFinished, OperationKind, Outcome};
use app::models::{
    AgentInstance, Backup, BackupCopy, Database, DatabaseBackup, Deployment, GitProvider, HubBackup, Project, Proxy,
    RecoveryKey, S3Destination, Server, Service, ServiceDomain, User,
};
use app::support::backup_compare::Level;
use app::support::backup_identity::Identity;
use app::support::{backups, database_backups, databases, deploys, hub_backups, operations, restores};
use hub_ops::archive;
use laravel::db;
use laravel::event::{self, Event};
use laravel::foundation::ApplicationBuilder;
use laravel::http::Method;
use laravel::http::client;
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const COMPOSE: &str = "services:\n  db:\n    image: docker.io/library/mariadb:11\n    volumes: ['data:/var/lib/mysql']\n  web:\n    image: docker.io/library/nginx:1.27\nvolumes:\n  data:\n";

/// A kilobyte of zeros, which is an empty tar, gzipped.
const EMPTY_ARCHIVE: &[u8] = b"\x1f\x8b\x08\x00\x00\x00\x00\x00\x02\xff\x63\x60\x18\x05\xa3\x60\x14\x8c\x54\x00\x00\x2e\xaf\xb5\xef\x00\x04\x00\x00";

/// Parts of what the hub runs in a volume to unpack a backup beside the present files, and to put it
/// in their place.
const UNPACKS: &str = "tar --extract --gzip";
const SWAPS: &str = "into_place()";

/// One file of five bytes.
static FULL_ARCHIVE: LazyLock<Vec<u8>> = LazyLock::new(|| {
    let tar = [
        archive::tar_header("./a", 5, 0),
        b"hello".to_vec(),
        vec![0; 507],
        archive::TAR_END.to_vec(),
    ]
    .concat();
    let mut gzipped = Vec::new();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime
            .block_on(archive::gzip(&mut tar.as_slice(), &mut gzipped))
            .unwrap();
        gzipped
    })
    .join()
    .unwrap()
});

/// Answers like `podman`. Each service has a directory named after its `app_name`: `ps` holds
/// its containers and `made` the names of those a deploy has just made, `calls` collects every command about it, a line in `fail` makes that command
/// fail and one in `refuse` every command it is part of, `room` holds how much fits on its disk, and while `hold` exists its volume commands and archives don't return. `hold-exec` does
/// the same for what runs inside a container, and `hold-swap` for the swap of a restore. While `helper` exists somebody has its volumes open. `missing` holds the volumes
/// it has yet to make, and while `keeps-old` exists the files from before a restore can't be deleted.
const PODMAN: &str = r#"#!/bin/sh
here=$(dirname "$0")
for dir in "$here"/*/; do
    app=$(basename "$dir")
    case "$*" in *"$app"*) ;; *) continue ;; esac
    echo "$*" | tr '\n' ' ' >> "$dir/calls"
    echo >> "$dir/calls"
    if grep -qxF -- "$*" "$dir/fail" 2>/dev/null; then
        echo "Error: refused by the test" >&2
        exit 125
    fi
    [ ! -e "$dir/refuse" ] || while read -r part; do
        case "$*" in *"$part"*) echo "Error: refused by the test" >&2; exit 125 ;; esac
    done < "$dir/refuse"
    case "$*" in
        create\ *) all="$*"; made=${all#*--name }; echo "${made%% *}" >> "$dir/made" ;;
        "stop "*) sed -i "s/\(\[\"$2\"\][^}]*\"State\":\"\)[a-z]*/\1exited/" "$dir/ps" ;;
        rename\ * | rm\ *) for name; do sed -i "/^$name\$/d" "$dir/made" 2>/dev/null; done ;;
    esac
    case "$*" in
        *label=rizzy.helper=*)
            [ ! -e "$dir/helper" ] || helper=$(printf '{"Id":"helper-of-%s","Names":["rizzy-hub-volume-0123456789abcdef"],"State":"running","Labels":{"rizzy.helper":"x"}}' "$app")
            echo "[$helper]"
            exit ;;
        "rm --force helper-of-"*) rm "$dir/helper" ;;
        ps\ *)
            listed=$(cat "$dir/ps")
            for name in $(cat "$dir/made" 2>/dev/null); do
                [ "$listed" = '[]' ] && listed='[' || listed="${listed%]},"
                listed="$listed{\"Id\":\"$name\",\"Names\":[\"$name\"],\"Image\":\"i\",\"State\":\"running\"}]"
            done
            echo "$listed"
            # Podman starts a crashing container again after a look that found it down.
            [ ! -e "$dir/crashing" ] || { cat "$dir/crashing" > "$dir/ps"; rm "$dir/crashing"; }
            exit ;;
        inspect\ *)
            shift 3
            separator=[
            for name; do
                printf '%s{"Id":"%s","Name":"%s","State":{"Status":"exited"},"Config":{"Labels":{"rizzy.stack":"%s"}}}' "$separator" "$name" "$name" "$app"
                separator=,
            done
            echo ']' ;;
        version\ *) echo 5.4.2 ;;
        volume\ inspect\ *)
            if grep -qxF -- "$3" "$dir/missing" 2>/dev/null; then echo "Error: no such volume $3" >&2; exit 125; fi
            echo "[{\"Name\":\"$3\",\"Driver\":\"local\",\"Labels\":{}}]" ;;
        volume\ *)
            for name; do sed -i "/^$name\$/d" "$dir/missing" 2>/dev/null; done
            while [ -e "$dir/hold" ]; do sleep 0.02; done
            [ "$2" != rm ] || [ ! -e "$dir/helper" ] || { echo "Error: volume is being used" >&2; exit 2; } ;;
        exec\ *) while [ -e "$dir/hold-exec" ]; do sleep 0.02; done ;;
        *\ --extract\ *) while [ -e "$dir/hold" ]; do sleep 0.02; done; cat > /dev/null ;;
        *into_place*)
            while [ -e "$dir/hold-swap" ]; do sleep 0.02; done
            [ ! -e "$dir/keeps-old" ] || echo left ;;
        *df\ --output*) cat "$dir/room" 2>/dev/null || echo 1000000000000 ;;
        *\ --create\ *) while [ -e "$dir/hold" ]; do sleep 0.02; done; echo archive ;;
    esac
    exit 0
done
case "$*" in ps\ *) echo '[]' ;; esac
"#;

static BIN: LazyLock<PathBuf> = LazyLock::new(|| {
    use std::os::unix::fs::PermissionsExt;

    let dir = std::env::temp_dir().join(format!("rizzy-fake-podman-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("podman"), PODMAN).unwrap();
    std::fs::set_permissions(dir.join("podman"), std::fs::Permissions::from_mode(0o755)).unwrap();
    dir
});

fn hub() -> Application {
    configured().create()
}

fn configured() -> ApplicationBuilder {
    app::testing::configure().with_env("HUB_PODMAN", BIN.join("podman").to_string_lossy())
}

/// A service whose `db` and `web` containers the stand-in reports as running.
struct Machine {
    service: Service,
    dir: PathBuf,
}

impl Machine {
    async fn new() -> laravel::Result<Self> {
        let project = create!(Project { name: "Lab" }).await?;
        let app_name = Service::app_name_for("Wiki");
        let dir = BIN.join(&app_name);
        std::fs::create_dir_all(&dir)?;
        let containers = json!([
            { "Id": "1", "Names": [format!("{app_name}-db")], "Image": "mariadb", "State": "running" },
            { "Id": "2", "Names": [format!("{app_name}-web")], "Image": "nginx", "State": "running" },
        ]);
        std::fs::write(dir.join("ps"), containers.to_string())?;
        let service = create!(Service {
            project: &project,
            name: "Wiki",
            app_name,
            compose: COMPOSE,
            status: "running",
            backup_enabled: true,
        })
        .await?;

        Ok(Self { service, dir })
    }

    fn container(&self, name: &str) -> String {
        format!("{}-{name}", self.service.app_name)
    }

    /// Its own scratch space: every test's rows start at the same ids.
    fn hub(&self, app: &Application) -> Hub {
        Hub {
            data_dir: self.dir.join("data").display().to_string(),
            ..app.config().section::<Hub>().clone()
        }
    }

    /// Somebody has a terminal open on every volume.
    fn open_a_terminal(&self) {
        std::fs::write(self.dir.join("helper"), "").unwrap();
    }

    fn assert_terminal_ended_first(&self) {
        let calls = self.calls();
        let changes = ["stop ", "rm ", "run ", "create ", "volume rm ", "volume create "];
        let first = calls
            .iter()
            .find(|call| changes.iter().any(|change| call.starts_with(change)));
        assert!(
            first.is_some_and(|call| call.starts_with("rm --force helper-of-")),
            "{calls:?}"
        );
    }

    fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.join("calls"))
            .unwrap_or_default()
            .lines()
            .map(|call| call.trim_end().to_owned())
            .collect()
    }

    fn was_asked(&self, part: &str) -> bool {
        self.calls().iter().any(|call| call.contains(part))
    }
}

/// A real server on this machine, for what a faked request can't do: take its time. Holds back the
/// answer to every request whose address contains `held` until `release`.
struct SlowServer {
    url: String,
    asked: Arc<Mutex<Vec<String>>>,
    holding: Arc<AtomicBool>,
}

impl SlowServer {
    async fn new(held: &'static str, answer: fn(&str) -> Vec<u8>) -> laravel::Result<Self> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let server = Self {
            url: format!("http://{}", listener.local_addr()?),
            asked: Arc::default(),
            holding: Arc::new(AtomicBool::new(true)),
        };

        let (asked, holding) = (server.asked.clone(), server.holding.clone());
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let (asked, holding) = (asked.clone(), holding.clone());
                tokio::spawn(async move {
                    let request = read_request(&mut stream).await?;
                    asked.lock().unwrap().push(request.clone());
                    while request.contains(held) && holding.load(Ordering::Relaxed) {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                    let body = answer(&request);
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    stream.write_all(head.as_bytes()).await?;
                    stream.write_all(&body).await?;
                    stream.shutdown().await
                });
            }
        });

        Ok(server)
    }

    /// The method and address of every request so far.
    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }

    async fn until_asked_for(&self, part: &str) -> laravel::Result<()> {
        until(async || Ok(self.asked().iter().any(|request| request.contains(part)))).await
    }

    fn release(&self) {
        self.holding.store(false, Ordering::Relaxed);
    }
}

/// Reads a whole request and answers its first line.
async fn read_request(stream: &mut tokio::net::TcpStream) -> std::io::Result<String> {
    let mut read = Vec::new();
    loop {
        if let Some(end) = read.windows(4).position(|part| part == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&read[..end]).into_owned();
            let length: usize = head
                .lines()
                .filter_map(|line| line.split_once(':'))
                .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                .map_or(0, |(_, length)| length.trim().parse().unwrap());
            if read.len() >= end + 4 + length {
                return Ok(head.lines().next().unwrap_or_default().to_owned());
            }
        }
        if stream.read_buf(&mut read).await? == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
    }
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

async fn destination() -> laravel::Result<S3Destination> {
    destination_at("garage", "http://10.213.7.2:3900").await
}

async fn destination_at(name: &str, endpoint: &str) -> laravel::Result<S3Destination> {
    create!(S3Destination {
        name,
        endpoint,
        region: "garage",
        bucket: "backups",
        access_key: "GK123",
        secret_key: "secret",
        path_style: true,
    })
    .await
}

async fn stored_backup(service: &Service) -> laravel::Result<Backup> {
    let mut backup = backups::create(service, "manual").await?;
    let volumes = service.stack().unwrap().backed_up_volumes().join("\n");
    update!(backup {
        status: "succeeded",
        volumes: Some(volumes)
    })
    .await?;
    update!(BackupCopy::query().filter(BackupCopy::backup_id.eq(backup.id)) { status: "succeeded" }).await?;

    Ok(backup)
}

async fn stored_dump(database: &Database) -> laravel::Result<DatabaseBackup> {
    let mut backup = database_backups::create(database, "manual").await?;
    update!(backup { status: "succeeded" }).await?;

    Ok(backup)
}

async fn managed_database(machine: &Machine) -> laravel::Result<Database> {
    let mut database = create!(Database {
        project_id: machine.service.project_id,
        server_id: None,
        service_id: None,
        name: "main",
        engine: "mariadb",
        version: Some("11.8".to_owned()),
        container: machine.container("main"),
        database_name: Some("main".to_owned()),
        username: Some("main".to_owned()),
        password: Some("0123456789abcdef0123".to_owned()),
        root_password: Some("fedcba98765432100123".to_owned()),
        log: None,
        runner: None,
    })
    .await?;
    update!(database { status: "running" }).await?;

    Ok(database)
}

async fn until(mut done: impl AsyncFnMut() -> laravel::Result<bool>) -> laravel::Result<()> {
    for _ in 0..1200 {
        if done().await? {
            return Ok(());
        }
        laravel::task::sleep(Duration::from_millis(25)).await;
    }

    panic!("it never happened");
}

#[laravel::test(app = crate::hub)]
async fn an_operation_another_process_still_runs_is_left_alone(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let machine = Machine::new().await?;
    let service = &machine.service;
    let scheduled = create!(Deployment {
        service: service,
        status: "running",
        runner: "cli-the-scheduler",
        heartbeat_at: laravel::now().timestamp() - 30.seconds(),
    })
    .await?;
    let page = format!("/services/{}", service.uuid);

    app.get(&page).with_cookies_from(&session).await.assert_ok();
    app.post(format!("{page}/deployments"))
        .with_cookies_from(&session)
        .from(&page)
        .await
        .assert_redirect();

    assert_eq!(Deployment::find_or_fail(scheduled.id).await?.status, "running");
    app.assert_database_count("deployments", 1).await;

    app.travel(3.minutes());
    deploys::recover().await?;

    let cut_off = Deployment::find_or_fail(scheduled.id).await?;
    assert_eq!(cut_off.status, "failed");
    assert!(cut_off.log.unwrap_or_default().contains("Run it again"));
    assert_eq!(Service::find_or_fail(service.id).await?.status, "failed");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn work_keeps_its_heartbeat_going(_app: Application) -> laravel::Result<()> {
    let beats = std::cell::Cell::new(0);
    let beat = || async {
        beats.set(beats.get() + 1);
        Err(laravel::Error::msg("the database is away for a moment"))
    };

    let answer = operations::alive(None, Duration::from_millis(5), beat, async {
        // Counted, not timed: a busy machine may take long over three beats.
        laravel::task::timeout(Duration::from_secs(30), async {
            while beats.get() < 3 {
                laravel::task::sleep(Duration::from_millis(5)).await;
            }
            "done"
        })
        .await
    })
    .await;

    assert_eq!(answer.expect("three beats"), "done");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_page_opened_during_a_restore_does_not_fail_it(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("10.213.7.2:3900/*", client::response().body(EMPTY_ARCHIVE));
    let session = unlocked(&app).await?;
    let machine = Machine::new().await?;
    let service = &machine.service;
    destination().await?;
    let backup = stored_backup(service).await?;
    std::fs::write(machine.dir.join("hold"), "")?;
    let page = format!("/services/{}", service.uuid);

    let restore = restores::restore(&backup, None, Level::Slight, machine.hub(&app)).await?;
    until(async || Ok(machine.was_asked(UNPACKS))).await?;
    let waiting = deploys::start_or_wait(service, machine.hub(&app)).await?;
    app.get(&page).with_cookies_from(&session).await.assert_ok();
    app.post(format!("{page}/deployments"))
        .with_cookies_from(&session)
        .from(&page)
        .await
        .assert_redirect();

    assert_eq!(Deployment::find_or_fail(restore.id).await?.status, "running");
    assert_eq!(Deployment::find_or_fail(waiting.id).await?.status, "waiting");
    app.assert_database_count("deployments", 2).await;

    // The machine slept: the last heartbeat is old, and the next one is still seconds away...
    app.travel(3.minutes());
    app.get(&page).with_cookies_from(&session).await.assert_ok();
    assert_eq!(Deployment::find_or_fail(restore.id).await?.status, "running");
    assert_eq!(Deployment::find_or_fail(waiting.id).await?.status, "waiting");

    std::fs::remove_file(machine.dir.join("hold"))?;
    let waited = || Deployment::query().filter(Deployment::uuid.eq(waiting.uuid));
    until(async || Ok(waited().first_or_fail().await?.finished_at.is_some())).await?;
    let restore = Deployment::find_or_fail(restore.id).await?;
    assert_eq!(restore.status, "succeeded", "{:?}", restore.log);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_deploy_that_waited_for_a_failed_restore_does_not_start(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("10.213.7.2:3900/*", client::response().body(EMPTY_ARCHIVE));
    let machine = Machine::new().await?;
    let service = &machine.service;
    destination().await?;
    let backup = stored_backup(service).await?;
    std::fs::write(machine.dir.join("hold"), "")?;
    std::fs::write(machine.dir.join("refuse"), format!("{SWAPS}\n"))?;

    let restore = restores::restore(&backup, None, Level::Slight, machine.hub(&app)).await?;
    let waiting = deploys::start_or_wait(service, machine.hub(&app)).await?;
    std::fs::remove_file(machine.dir.join("hold"))?;
    until(async || Ok(Deployment::find_or_fail(waiting.id).await?.finished_at.is_some())).await?;

    assert_eq!(Deployment::find_or_fail(restore.id).await?.status, "failed");
    let waiting = Deployment::find_or_fail(waiting.id).await?;
    assert_eq!(waiting.status, "failed");
    assert!(
        waiting
            .log
            .unwrap_or_default()
            .contains("restore before this deploy failed")
    );
    app.assert_database_count("deployments", 2).await;
    assert_eq!(Service::find_or_fail(service.id).await?.status, "failed");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn nothing_touches_a_service_while_it_is_backed_up(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("10.213.7.2:3900/*", client::response().body(""));
    let session = unlocked(&app).await?;
    let machine = Machine::new().await?;
    let service = &machine.service;
    destination().await?;
    std::fs::write(machine.dir.join("hold"), "")?;
    let page = format!("/services/{}", service.uuid);

    let backup = backups::start(service, "schedule", machine.hub(&app))
        .await?
        .expect("nothing else is going on");
    until(async || Ok(machine.calls().iter().any(|call| call.contains(" --create ")))).await?;
    let archiving = machine.calls().len();
    for request in [
        app.post(format!("{page}/deployments")),
        app.post(format!("{page}/stops")),
        app.delete(&page),
        app.post(format!("{page}/backups")),
        app.post(format!("/containers/local/{}/actions", machine.container("db")))
            .form([("action", "start")]),
    ] {
        let refused = request.with_cookies_from(&session).from(&page).await;
        refused.assert_redirect_to(&page);
        let shown = app.get(&page).with_cookies_from(&session).await;
        assert!(
            json!(shown.assert_inertia().page())
                .to_string()
                .contains("A backup of this service is running"),
            "says why"
        );
    }
    app.assert_database_count("deployments", 0).await;
    app.assert_database_count("backups", 1).await;
    app.get(&page)
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals(
            "activity",
            json!({
                "deploying": false,
                "backing_up": true,
                "finishing": false,
                "storing_upload": false,
                "waits_for": null,
            }),
        );

    let waiting = deploys::start(service, deploys::Action::Deploy, machine.hub(&app)).await?;
    let pushed_again = deploys::start_or_wait(service, machine.hub(&app)).await?;
    assert_eq!((waiting.status.as_str(), waiting.id), ("waiting", pushed_again.id));
    app.travel(3.minutes());
    deploys::recover().await?;
    assert_eq!(Deployment::find_or_fail(waiting.id).await?.status, "waiting");
    let touched: Vec<String> = machine.calls().split_off(archiving);
    assert!(
        touched
            .iter()
            .all(|call| call.starts_with("ps ") || call.starts_with("inspect ")),
        "{touched:?}"
    );

    std::fs::remove_file(machine.dir.join("hold"))?;
    until(async || Ok(Deployment::find_or_fail(waiting.id).await?.finished_at.is_some())).await?;
    assert_eq!(Backup::find_or_fail(backup.id).await?.status, "succeeded");
    app.assert_database_count("deployments", 1).await;

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_page_says_what_is_done_to_a_service_and_then_how_it_ended(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let machine = Machine::new().await?;
    let service = &machine.service;
    let page = format!("/services/{}", service.uuid);
    let props = async || {
        app.get(&page)
            .with_cookies_from(&session)
            .await
            .assert_inertia()
            .page()
            .props
            .clone()
    };
    assert_eq!(props().await["outcome"], json!(null));

    for (action, shown) in [
        ("stop", "stopping"),
        ("restore", "restoring"),
        ("remove", "removing"),
        ("deploy", "deploying"),
    ] {
        let mut operation = create!(Deployment {
            service: service,
            action,
            status: "running",
            heartbeat_at: laravel::now(),
            runner: Some("another-process"),
        })
        .await?;
        let mut row = Service::find_or_fail(service.id).await?;
        let stored = if action == "restore" { "running" } else { "deploying" };
        update!(row { status: stored }).await?;
        let during = props().await;
        assert_eq!(during["service"]["status"], shown, "{action}");
        assert_eq!(during["outcome"], json!(null), "it hasn't ended");
        update!(operation {
            status: "succeeded",
            finished_at: laravel::now()
        })
        .await?;
    }
    assert_eq!(props().await["outcome"]["text"], "Deployed.");

    app.travel(1.minutes());
    create!(Backup {
        service: service,
        trigger: "manual",
        prefix: "p",
        status: "failed",
        log: Some("▸ Stop\n\n✗ No destination accepted the backup.\n"),
        finished_at: laravel::now(),
    })
    .await?;
    let outcome = &props().await["outcome"];
    assert_eq!(outcome["ok"], false);
    assert_eq!(
        outcome["text"],
        "The backup failed: No destination accepted the backup."
    );

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn of_two_backups_asked_for_at_once_only_one_starts(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("10.213.7.2:3900/*", client::response().body(""));
    let session = unlocked(&app).await?;
    let machine = Machine::new().await?;
    destination().await?;
    std::fs::write(machine.dir.join("hold"), "")?;
    let path = format!("/services/{}/backups", machine.service.uuid);

    let (first, second) = tokio::join!(async { app.post(&path).with_cookies_from(&session).await }, async {
        app.post(&path).with_cookies_from(&session).await
    },);
    first.assert_redirect();
    second.assert_redirect();
    app.assert_database_count("backups", 1).await;

    std::fs::remove_file(machine.dir.join("hold"))?;
    until(async || Ok(!backups::busy(&machine.service).await?)).await
}

/// Makes the database do what the scheduler's process could: begin a deployment or a backup right
/// after the hub recorded one of its own, before it looks again.
async fn meanwhile(ours: &str, theirs: &str) -> laravel::Result<()> {
    let triggers = match (ours, theirs) {
        ("deployment", "deployment") => db::query!(
            "CREATE TRIGGER meanwhile AFTER INSERT ON deployments WHEN NEW.status = 'queued'
             BEGIN UPDATE deployments SET status = 'running' WHERE runner = 'cli-the-scheduler'; END"
        ),
        ("deployment", "backup") => db::query!(
            "CREATE TRIGGER meanwhile AFTER INSERT ON deployments WHEN NEW.status = 'queued'
             BEGIN UPDATE backups SET status = 'running' WHERE runner = 'cli-the-scheduler'; END"
        ),
        ("handover", "backup") => db::query!(
            "CREATE TRIGGER meanwhile AFTER UPDATE ON deployments WHEN NEW.status = 'queued'
             BEGIN UPDATE backups SET status = 'running' WHERE runner = 'cli-the-scheduler'; END"
        ),
        ("backup", "backup") => db::query!(
            "CREATE TRIGGER meanwhile AFTER INSERT ON backups WHEN NEW.status = 'queued'
             BEGIN UPDATE backups SET status = 'running' WHERE runner = 'cli-the-scheduler'; END"
        ),
        ("database backup", "database backup") => db::query!(
            "CREATE TRIGGER meanwhile AFTER INSERT ON database_backups WHEN NEW.status = 'queued'
             BEGIN UPDATE database_backups SET status = 'running' WHERE runner = 'cli-the-scheduler'; END"
        ),
        ("database backup", "restore") => db::query!(
            "CREATE TRIGGER meanwhile AFTER INSERT ON database_backups WHEN NEW.status = 'queued'
             BEGIN UPDATE databases SET status = 'restoring', runner = 'web-the-panel'; END"
        ),
        ("hub backup", "hub backup") => db::query!(
            "CREATE TRIGGER meanwhile AFTER INSERT ON hub_backups WHEN NEW.status = 'queued'
             BEGIN UPDATE hub_backups SET status = 'running' WHERE runner = 'cli-the-scheduler'; END"
        ),
        _ => unreachable!("no test arranges that"),
    };
    triggers.unprepared().await?;

    Ok(())
}

/// Rows of the scheduler's that have ended, for `meanwhile` to bring to life.
async fn ended_by_the_scheduler(service: &Service) -> laravel::Result<()> {
    create!(Deployment {
        service: service,
        status: "succeeded",
        runner: "cli-the-scheduler",
        heartbeat_at: laravel::now(),
    })
    .await?;
    let mut backup = stored_backup(service).await?;
    update!(backup {
        runner: Some("cli-the-scheduler".to_owned())
    })
    .await?;

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn an_operation_steps_back_when_another_process_was_first(app: Application) -> laravel::Result<()> {
    let machine = Machine::new().await?;
    ended_by_the_scheduler(&machine.service).await?;
    meanwhile("deployment", "deployment").await?;

    let stop = deploys::start_if_free(&machine.service, deploys::Action::Stop, machine.hub(&app)).await?;

    assert!(stop.is_none());
    app.assert_database_count("deployments", 1).await;

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn an_operation_steps_back_for_a_backup_that_began_meanwhile(app: Application) -> laravel::Result<()> {
    let machine = Machine::new().await?;
    ended_by_the_scheduler(&machine.service).await?;
    meanwhile("deployment", "backup").await?;

    let stop = deploys::start_if_free(&machine.service, deploys::Action::Stop, machine.hub(&app)).await?;

    assert!(stop.is_none());
    app.assert_database_count("deployments", 1).await;

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_backup_steps_back_when_another_process_was_first(app: Application) -> laravel::Result<()> {
    let machine = Machine::new().await?;
    ended_by_the_scheduler(&machine.service).await?;
    meanwhile("backup", "backup").await?;

    let second = backups::start(&machine.service, "manual", machine.hub(&app)).await?;

    assert!(second.is_none());
    app.assert_database_count("backups", 1).await;

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_dump_steps_back_when_another_process_was_first(app: Application) -> laravel::Result<()> {
    let machine = Machine::new().await?;
    let database = managed_database(&machine).await?;
    let mut theirs = database_backups::create(&database, "schedule").await?;
    update!(theirs {
        status: "succeeded",
        runner: Some("cli-the-scheduler".to_owned()),
    })
    .await?;
    meanwhile("database backup", "database backup").await?;

    let second = database_backups::start(&database, "manual", machine.hub(&app)).await?;

    assert!(second.is_none());
    app.assert_database_count("database_backups", 1).await;

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_dump_steps_back_for_a_restore_that_began_meanwhile(_app: Application) -> laravel::Result<()> {
    let machine = Machine::new().await?;
    let database = managed_database(&machine).await?;
    meanwhile("database backup", "restore").await?;

    assert!(database_backups::claim(&database, "schedule").await?.is_none());
    assert!(!database_backups::running(&database).await?);

    Ok(())
}

/// The nightly run lists what is due once and then takes hours, so what it knows of a database is
/// old by the time its turn comes.
#[laravel::test(app = crate::hub)]
async fn the_nightly_run_leaves_a_database_alone_that_is_restored_since(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("10.213.7.2:3900/*", client::response().body("select 1;"));
    let machine = Machine::new().await?;
    destination().await?;
    let listed = managed_database(&machine).await?;
    let backup = stored_dump(&listed).await?;
    let mut database = Database::find_or_fail(listed.id).await?;
    std::fs::write(machine.dir.join("hold-exec"), "")?;

    assert!(database_backups::restore(&mut database, &backup, machine.hub(&app)).await?);
    until(async || Ok(machine.calls().iter().any(|call| call.starts_with("exec ")))).await?;
    assert!(database_backups::claim(&listed, "schedule").await?.is_none());

    // A restore that failed halfway leaves a database that answers, but not one worth keeping...
    update!(database { status: "failed" }).await?;
    std::fs::remove_file(machine.dir.join("hold-exec"))?;
    assert!(database_backups::claim(&listed, "schedule").await?.is_none());
    assert!(database_backups::claim(&listed, "manual").await?.is_some());

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn the_nightly_run_leaves_a_service_alone_whose_restore_failed_since(_app: Application) -> laravel::Result<()> {
    let mut machine = Machine::new().await?;
    let listed = machine.service.clone();
    update!(machine.service { status: "failed" }).await?;

    assert!(backups::claim(&listed, "schedule").await?.is_none());
    assert!(backups::claim(&listed, "manual").await?.is_some());

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn nothing_touches_a_database_while_it_is_dumped(app: Application) -> laravel::Result<()> {
    let machine = Machine::new().await?;
    let mut database = managed_database(&machine).await?;
    let backup = stored_dump(&database).await?;
    let mut dump = database_backups::claim(&database, "schedule")
        .await?
        .expect("nothing else is going on");

    for action in [
        databases::Action::Deploy,
        databases::Action::Remove { volume: true },
        databases::Action::Restore { backup_id: backup.id },
    ] {
        assert!(!databases::start(&mut database, action, machine.hub(&app)).await?);
        assert_eq!(Database::find_or_fail(database.id).await?.status, "running");
    }
    assert!(machine.calls().is_empty(), "{:?}", machine.calls());

    // One whose process died is in nobody's way...
    update!(dump {
        heartbeat_at: laravel::now().timestamp() - 5.minutes()
    })
    .await?;
    assert!(databases::start(&mut database, databases::Action::Deploy, machine.hub(&app)).await?);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_hub_backup_steps_back_when_another_process_was_first(app: Application) -> laravel::Result<()> {
    let machine = Machine::new().await?;
    create!(RecoveryKey { recipient: "age1test" }).await?;
    let mut theirs = hub_backups::create("schedule").await?;
    update!(theirs {
        status: "succeeded",
        runner: Some("cli-the-scheduler".to_owned()),
    })
    .await?;
    meanwhile("hub backup", "hub backup").await?;

    let second = hub_backups::start("manual", machine.hub(&app)).await?;

    assert!(second.is_none());
    app.assert_database_count("hub_backups", 1).await;

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_waiting_deploy_goes_on_waiting_for_a_backup_that_began_meanwhile(app: Application) -> laravel::Result<()> {
    let machine = Machine::new().await?;
    ended_by_the_scheduler(&machine.service).await?;
    let waiting = create!(Deployment {
        service: &machine.service,
        status: "waiting",
        runner: deploys::runner(),
    })
    .await?;
    meanwhile("handover", "backup").await?;

    app.tick("waiting-deploys").await?;
    laravel::task::sleep(Duration::from_millis(500)).await;

    assert_eq!(Deployment::find_or_fail(waiting.id).await?.status, "waiting");
    assert!(machine.calls().is_empty(), "{:?}", machine.calls());

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_push_that_waited_for_a_backup_whose_process_died_is_deployed(app: Application) -> laravel::Result<()> {
    let machine = Machine::new().await?;
    let mut backup = backups::create(&machine.service, "schedule").await?;
    update!(backup {
        status: "running",
        runner: Some("cli-the-scheduler".to_owned()),
    })
    .await?;
    let pushed = deploys::start_or_wait(&machine.service, machine.hub(&app)).await?;

    app.tick("waiting-deploys").await?;
    laravel::task::sleep(Duration::from_millis(300)).await;
    assert_eq!(Deployment::find_or_fail(pushed.id).await?.status, "waiting");

    app.travel(3.minutes());
    deploys::recover().await?;
    assert_eq!(Backup::find_or_fail(backup.id).await?.status, "failed");
    assert_eq!(Deployment::find_or_fail(pushed.id).await?.status, "waiting");

    app.tick("waiting-deploys").await?;
    until(async || Ok(Deployment::find_or_fail(pushed.id).await?.finished_at.is_some())).await?;
    let pushed = Deployment::find_or_fail(pushed.id).await?;
    assert_eq!(pushed.status, "succeeded", "{:?}", pushed.log);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_deploy_does_not_follow_a_restore_whose_process_died(app: Application) -> laravel::Result<()> {
    let machine = Machine::new().await?;
    create!(Deployment {
        service: &machine.service,
        action: "restore",
        status: "running",
        runner: "cli-gone",
        heartbeat_at: laravel::now(),
    })
    .await?;
    let waiting = deploys::start_or_wait(&machine.service, machine.hub(&app)).await?;

    app.travel(3.minutes());
    app.tick("waiting-deploys").await?;
    until(async || Ok(Deployment::find_or_fail(waiting.id).await?.finished_at.is_some())).await?;

    let waiting = Deployment::find_or_fail(waiting.id).await?;
    assert_eq!(waiting.status, "failed");
    let log = waiting.log.unwrap_or_default();
    assert!(log.contains("restore before this deploy failed"), "{log}");
    assert!(
        machine.calls().iter().all(|call| !call.starts_with("run ")),
        "{:?}",
        machine.calls()
    );

    Ok(())
}

/// The scheduler's process ends soon after its tasks do, and a deploy still running then is cut
/// off.
#[laravel::test(app = crate::hub)]
async fn a_backup_is_over_only_once_the_deploy_that_waited_is(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("10.213.7.2:3900/*", client::response().body(""));
    let machine = Machine::new().await?;
    destination().await?;
    let backup = backups::create(&machine.service, "schedule").await?;
    let pushed = deploys::start_or_wait(&machine.service, machine.hub(&app)).await?;
    assert_eq!(pushed.status, "waiting");

    backups::run(backup.id, machine.hub(&app)).await?;

    assert_eq!(Deployment::find_or_fail(pushed.id).await?.status, "succeeded");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_backup_lets_an_operation_that_was_first_finish(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("10.213.7.2:3900/*", client::response().body(""));
    let machine = Machine::new().await?;
    destination().await?;
    let mut theirs = create!(Deployment {
        service: &machine.service,
        status: "running",
        runner: "cli-the-scheduler",
        heartbeat_at: laravel::now(),
    })
    .await?;

    // The scheduler recorded its operation right after the backup had found the service free...
    let backup = backups::create(&machine.service, "manual").await?;
    laravel::task::background(backups::run(backup.id, machine.hub(&app)))?;
    laravel::task::sleep(Duration::from_millis(300)).await;
    assert!(machine.calls().is_empty(), "{:?}", machine.calls());

    update!(theirs { status: "succeeded" }).await?;
    until(async || Ok(Backup::find_or_fail(backup.id).await?.finished_at.is_some())).await?;
    assert_eq!(Backup::find_or_fail(backup.id).await?.status, "succeeded");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_deploy_shows_signs_of_life_until_its_follow_up_work_is_done(_app: Application) -> laravel::Result<()> {
    let machine = Machine::new().await?;
    let long_ago = laravel::now().timestamp() - 5.minutes();
    let deployment = create!(Deployment {
        service: &machine.service,
        status: "succeeded",
        runner: "web-gone/1",
        heartbeat_at: long_ago,
    })
    .await?;

    deploys::beat(&deployment).await?;

    let seen = Deployment::find_or_fail(deployment.id).await?.heartbeat_at;
    assert!(seen.is_some_and(|seen| seen > long_ago), "{seen:?}");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_container_that_will_not_stop_leaves_the_others_running(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let machine = Machine::new().await?;
    destination().await?;
    let (db, web) = (machine.container("db"), machine.container("web"));
    std::fs::write(machine.dir.join("fail"), format!("stop {web}\n"))?;

    let backup = backups::create(&machine.service, "manual").await?;
    backups::run(backup.id, machine.hub(&app)).await?;

    let backup = Backup::find_or_fail(backup.id).await?;
    assert_eq!(backup.status, "failed");
    assert!(backup.log.unwrap_or_default().contains("refused by the test"));
    let calls: Vec<String> = machine
        .calls()
        .into_iter()
        .filter(|call| !call.starts_with("ps "))
        .collect();
    assert_eq!(
        calls,
        [
            format!("volume inspect {}_data", machine.service.app_name),
            format!("stop {db}"),
            format!("stop {web}"),
            format!("start {web}"),
            format!("start {db}")
        ],
        "nothing is archived while a container may still write"
    );

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn open_files_and_terminals_end_before_a_backup_stops_anything(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("10.213.7.2:3900/*", client::failed_connection());
    let machine = Machine::new().await?;
    destination().await?;

    machine.open_a_terminal();

    let backup = backups::create(&machine.service, "schedule").await?;
    backups::run(backup.id, machine.hub(&app)).await?;
    machine.assert_terminal_ended_first();

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn open_files_and_terminals_end_before_a_restore_touches_anything(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("10.213.7.2:3900/*", client::response().body(EMPTY_ARCHIVE));
    let machine = Machine::new().await?;
    destination().await?;
    let backup = stored_backup(&machine.service).await?;
    machine.open_a_terminal();

    restores::restore(&backup, None, Level::Slight, machine.hub(&app)).await?;
    until(async || Ok(machine.calls().iter().any(|call| call.contains(" --extract ")))).await?;
    machine.assert_terminal_ended_first();

    Ok(())
}

/// Reading a volume is allowed while the hub unpacks beside its files, but not while it replaces them.
#[laravel::test(app = crate::hub)]
async fn a_download_begun_while_a_restore_unpacks_ends_before_the_swap(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("10.213.7.2:3900/*", client::response().body(EMPTY_ARCHIVE));
    destination().await?;
    for fails in [false, true] {
        let machine = Machine::new().await?;
        let backup = stored_backup(&machine.service).await?;
        let volume = format!("{}_data", machine.service.app_name);
        std::fs::write(machine.dir.join("hold"), "")?;
        if fails {
            std::fs::write(machine.dir.join("missing"), format!("{volume}\n"))?;
        }

        let restore = restores::restore(&backup, None, Level::Slight, machine.hub(&app)).await?;
        if fails {
            until(async || Ok(machine.was_asked("volume create"))).await?;
            std::fs::write(machine.dir.join("refuse"), format!("{UNPACKS}\n"))?;
        } else {
            until(async || Ok(machine.was_asked(UNPACKS))).await?;
        }
        machine.open_a_terminal();
        std::fs::remove_file(machine.dir.join("hold"))?;
        until(async || Ok(Deployment::find_or_fail(restore.id).await?.finished_at.is_some())).await?;

        let calls = machine.calls();
        let place = |part: &str| calls.iter().position(|call| call.contains(part));
        let ended = place("rm --force helper-of-");
        let replaced = place(if fails { "volume rm" } else { SWAPS });
        assert!(ended.is_some() && replaced.is_some() && ended < replaced, "{calls:?}");
        let log = Deployment::find_or_fail(restore.id).await?.log.unwrap_or_default();
        assert_eq!(log.contains("Nothing was changed"), fails, "{log}");
        assert!(!log.contains("The new, empty volume"), "{log}");
    }

    Ok(())
}

/// The swap of a large volume takes its time, and the next one can be read until its own.
#[laravel::test(app = crate::hub)]
async fn a_download_begun_during_the_first_swap_ends_before_the_second(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("10.213.7.2:3900/*", client::response().body(EMPTY_ARCHIVE));
    destination().await?;
    let mut machine = Machine::new().await?;
    let compose = COMPOSE.replace(
        "volumes:\n  data:",
        "    volumes: ['cache:/c']\nvolumes:\n  cache:\n  data:",
    );
    update!(machine.service { compose }).await?;
    let backup = stored_backup(&machine.service).await?;
    assert_eq!(backup.volume_names().len(), 2);
    std::fs::write(machine.dir.join("hold-swap"), "")?;

    let restore = restores::restore(&backup, None, Level::Slight, machine.hub(&app)).await?;
    until(async || Ok(machine.was_asked(SWAPS))).await?;
    machine.open_a_terminal();
    std::fs::remove_file(machine.dir.join("hold-swap"))?;
    until(async || Ok(Deployment::find_or_fail(restore.id).await?.finished_at.is_some())).await?;

    let calls = machine.calls();
    let places = |part: &str| -> Vec<usize> {
        let found = calls.iter().enumerate().filter(|(_, call)| call.contains(part));
        found.map(|(at, _)| at).collect()
    };
    let (swaps, ended) = (places(SWAPS), places("rm --force helper-of-"));
    assert_eq!((swaps.len(), ended.len()), (2, 1), "{calls:?}");
    assert!(swaps[0] < ended[0] && ended[0] < swaps[1], "{calls:?}");

    Ok(())
}

/// The restored files are in place, so the restore worked, but the old ones still take room.
#[laravel::test(app = crate::hub)]
async fn a_restore_says_when_the_files_from_before_it_stay(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("10.213.7.2:3900/*", client::response().body(EMPTY_ARCHIVE));
    destination().await?;
    for stays in [false, true] {
        let machine = Machine::new().await?;
        let backup = stored_backup(&machine.service).await?;
        if stays {
            std::fs::write(machine.dir.join("keeps-old"), "")?;
        }

        let restore = restores::restore(&backup, None, Level::Slight, machine.hub(&app)).await?;
        until(async || Ok(Deployment::find_or_fail(restore.id).await?.finished_at.is_some())).await?;

        let restore = Deployment::find_or_fail(restore.id).await?;
        let log = restore.log.unwrap_or_default();
        assert_eq!(restore.status, "succeeded", "{log}");
        assert_eq!(
            log.contains(&format!("still in .rizzy-old of {}_data", machine.service.app_name)),
            stays,
            "{log}"
        );
    }

    Ok(())
}

/// The one that was there first goes on, whichever it is.
#[laravel::test(app = crate::hub)]
async fn a_backup_is_never_restored_while_it_is_deleted(app: Application) -> laravel::Result<()> {
    let s3 = SlowServer::new("DELETE", |_| Vec::new()).await?;
    let machine = Machine::new().await?;
    let session = unlocked(&app).await?;
    destination_at("garage", &s3.url).await?;
    let backup = stored_backup(&machine.service).await?;

    let deleting = async { backups::delete(&backup).await };
    let restoring = async {
        s3.until_asked_for("DELETE").await?;
        let restore = restores::restore_if_free(&backup, None, Level::Slight, machine.hub(&app)).await?;
        assert!(restore.is_none());
        let page = format!("/services/{}", machine.service.uuid);
        app.post(format!("/backups/{}/restores", backup.uuid))
            .with_cookies_from(&session)
            .from(&page)
            .form([("server", "local"), ("accepts", "major")])
            .await
            .assert_redirect();
        let told = app.get(&page).with_cookies_from(&session).await.text();
        assert!(told.contains("This backup is being deleted."), "{told}");
        s3.release();
        Ok(())
    };
    let (deleted, ()) = tokio::try_join!(deleting, restoring)?;
    assert_eq!(deleted, Ok(()));
    app.assert_database_count("deployments", 0).await;
    let gone = restores::restore_if_free(&backup, None, Level::Slight, machine.hub(&app)).await?;
    assert!(gone.is_none());
    app.assert_database_count("deployments", 0).await;

    let s3 = SlowServer::new(".tar.gz", |_| EMPTY_ARCHIVE.to_vec()).await?;
    update!(S3Destination::query() { endpoint: s3.url.clone() }).await?;
    let backup = stored_backup(&machine.service).await?;
    let restore = restores::restore(&backup, None, Level::Slight, machine.hub(&app)).await?;
    s3.until_asked_for("GET").await?;
    assert!(backups::delete(&backup).await?.is_err());
    assert!(!s3.asked().iter().any(|request| request.starts_with("DELETE")));
    s3.release();
    until(async || Ok(Deployment::find_or_fail(restore.id).await?.finished_at.is_some())).await?;
    assert_eq!(Deployment::find_or_fail(restore.id).await?.status, "succeeded");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn open_files_and_terminals_end_before_a_removal_with_volumes(app: Application) -> laravel::Result<()> {
    let machine = Machine::new().await?;
    let session = unlocked(&app).await?;
    machine.open_a_terminal();

    app.delete(format!("/services/{}", machine.service.uuid))
        .with_cookies_from(&session)
        .form([("volumes", "1")])
        .await
        .assert_redirect();
    until(async || Ok(Service::find(machine.service.id).await?.is_none())).await?;
    machine.assert_terminal_ended_first();
    assert!(machine.calls().iter().any(|call| call.starts_with("volume rm")));

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn open_files_and_terminals_end_before_a_database_is_deployed_or_removed(
    app: Application,
) -> laravel::Result<()> {
    for action in [databases::Action::Deploy, databases::Action::Remove { volume: true }] {
        let machine = Machine::new().await?;
        let mut database = managed_database(&machine).await?;
        machine.open_a_terminal();

        databases::start(&mut database, action, machine.hub(&app)).await?;
        until(async || {
            let row = Database::find(database.id).await?;
            Ok(row.is_none_or(|row| !databases::is_busy(&row)))
        })
        .await?;
        machine.assert_terminal_ended_first();
    }

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_backup_that_was_not_stored_still_says_which_container_is_down(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("10.213.7.2:3900/*", client::failed_connection());
    let machine = Machine::new().await?;
    destination().await?;
    let web = machine.container("web");
    std::fs::write(machine.dir.join("fail"), format!("start {web}\n"))?;

    let backup = backups::create(&machine.service, "schedule").await?;
    backups::run(backup.id, machine.hub(&app)).await?;

    let log = Backup::find_or_fail(backup.id).await?.log.unwrap_or_default();
    let error = log.rsplit_once('✗').map(|(_, error)| error).unwrap_or_default();
    assert!(error.contains("No destination accepted the backup"), "{log}");
    assert!(error.contains(&format!("{web} did not start again")), "{log}");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_backup_cut_off_by_a_restart_stops_blocking_and_says_what_may_be_down(
    app: Application,
) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let machine = Machine::new().await?;
    destination().await?;
    create!(RecoveryKey { recipient: "age1test" }).await?;
    let mut backup = backups::create(&machine.service, "schedule").await?;
    update!(backup { status: "running" }).await?;
    let hub_backup = hub_backups::create("schedule").await?;
    let page = format!("/services/{}", machine.service.uuid);

    app.get(&page).with_cookies_from(&session).await.assert_ok();
    assert!(backups::busy(&machine.service).await?);
    assert!(hub_backups::busy().await?);

    app.travel(3.minutes());
    app.get(&page).with_cookies_from(&session).await.assert_ok();

    let backup = Backup::find_or_fail(backup.id).await?;
    assert_eq!(backup.status, "failed");
    assert!(backup.log.unwrap_or_default().contains("may still be down"));
    let copy = BackupCopy::query().first().await?.expect("one copy per destination");
    assert_eq!(copy.status, "failed");
    assert!(!backups::busy(&machine.service).await?);
    assert!(!hub_backups::busy().await?);
    assert_eq!(HubBackup::find_or_fail(hub_backup.id).await?.status, "failed");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn every_operation_announces_its_end_once(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("s3.example.com/*", client::failed_connection());
    let events = event::fake().only::<OperationFinished>();
    let machine = Machine::new().await?;
    let service = &machine.service;
    destination().await?;
    destination_at("remote", "https://s3.example.com").await?;

    let backup = backups::create(service, "manual").await?;
    std::fs::write(
        machine.dir.join("fail"),
        format!("start {}\n", machine.container("web")),
    )?;
    backups::run(backup.id, machine.hub(&app)).await?;
    let deployment = create!(Deployment {
        service: service,
        action: "stop",
        status: "queued",
        runner: deploys::runner(),
    })
    .await?;
    std::fs::write(machine.dir.join("fail"), format!("stop {}\n", machine.container("web")))?;
    deploys::running(deployment.id, deploys::Action::Stop, machine.hub(&app)).await?;
    deploys::recover().await?;

    until(async || Ok(events.dispatched::<OperationFinished>().len() >= 2)).await?;
    let mut heard = events.dispatched::<OperationFinished>();
    assert_eq!(heard.len(), 2, "{heard:?}");
    heard.sort_by_key(|event| event.kind == OperationKind::Stop);
    assert!(heard.iter().all(|event| event.subject == Some(service.uuid)));
    assert_eq!(
        (heard[0].kind, heard[0].outcome),
        (OperationKind::Backup, Outcome::Partial)
    );
    assert!(heard[0].summary.starts_with("Wiki: backup finished, but "));
    assert!(heard[0].summary.contains("did not start again"), "{}", heard[0].summary);
    assert!(heard[0].summary.contains("remote has no copy"), "{}", heard[0].summary);
    assert_eq!(
        (heard[1].kind, heard[1].outcome),
        (OperationKind::Stop, Outcome::Failed)
    );
    assert!(
        heard[1].summary.starts_with("Wiki: stop failed: "),
        "{}",
        heard[1].summary
    );

    Ok(())
}

fn app_with_a_slow_listener() -> Application {
    configured()
        .with_events(|events, _| {
            events.listen(async |_: Event<OperationFinished>| -> laravel::Result<()> {
                laravel::task::sleep(Duration::from_secs(20)).await;
                Ok(())
            });
        })
        .create()
}

#[laravel::test(app = app_with_a_slow_listener)]
async fn a_restored_service_stays_busy_until_its_deploy_and_no_listener_holds_it_up(
    app: Application,
) -> laravel::Result<()> {
    let _http = client::fake().with("10.213.7.2:3900/*", client::response().body(EMPTY_ARCHIVE));
    let machine = Machine::new().await?;
    destination().await?;
    let backup = stored_backup(&machine.service).await?;

    let restore = restores::restore(&backup, None, Level::Slight, machine.hub(&app)).await?;
    until(async || Ok(Deployment::find_or_fail(restore.id).await?.finished_at.is_some())).await?;
    let follow_up = Deployment::query()
        .filter(Deployment::action.eq("deploy"))
        .first()
        .await?
        .expect("recorded before the restore ended");
    until(async || Ok(Deployment::find_or_fail(follow_up.id).await?.finished_at.is_some())).await?;

    app.assert_database_count("deployments", 2).await;

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn an_operation_given_up_cannot_end_the_one_after_it(app: Application) -> laravel::Result<()> {
    let machine = Machine::new().await?;
    std::fs::write(machine.dir.join("hold"), "")?;
    let mut database = managed_database(&machine).await?;

    databases::start(
        &mut database,
        databases::Action::Remove { volume: true },
        machine.hub(&app),
    )
    .await?;
    until(async || Ok(machine.calls().iter().any(|call| call.starts_with("volume rm")))).await?;
    update!(database {
        status: "deploying",
        runner: Some(operations::runner()),
    })
    .await?;
    std::fs::remove_file(machine.dir.join("hold"))?;
    laravel::task::sleep(Duration::from_millis(500)).await;

    assert_eq!(Database::find_or_fail(database.id).await?.status, "deploying");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_removal_takes_the_domains_along_only_once_it_worked(app: Application) -> laravel::Result<()> {
    let machine = Machine::new().await?;
    let session = unlocked(&app).await?;
    let server = create!(Server {
        name: "gone",
        host: "127.0.0.1",
        port: 1,
        username: "podman",
        public_key: "",
    })
    .await?;
    let proxy = create!(Proxy { server: &server }).await?;
    let domain = create!(ServiceDomain {
        service_id: Some(machine.service.id),
        proxy: &proxy,
        hostname: "wiki.example.com",
        protocol: "http",
        scope: "public",
        port: 80,
        public_port: 443,
    })
    .await?;
    let page = format!("/services/{}", machine.service.uuid);
    let remove = async || -> laravel::Result<Deployment> {
        app.delete(&page).with_cookies_from(&session).await.assert_redirect();
        Ok(Deployment::query()
            .order_by(Deployment::id.desc())
            .first()
            .await?
            .expect("a removal"))
    };
    let web = machine.container("web");
    std::fs::write(machine.dir.join("fail"), format!("rm --force {web}\n"))?;

    let failed = remove().await?;
    until(async || Ok(Deployment::find_or_fail(failed.id).await?.finished_at.is_some())).await?;
    app.assert_model_exists(&domain).await;

    std::fs::write(machine.dir.join("fail"), "")?;
    remove().await?;
    until(async || Ok(Service::find(machine.service.id).await?.is_none())).await?;
    app.assert_model_missing(&domain).await;

    Ok(())
}

fn app_with_a_broken_listener() -> Application {
    configured()
        .with_events(|events, _| {
            events.listen(async |event: Event<OperationFinished>| -> laravel::Result<()> {
                panic!("a listener broke on {}", event.summary);
            });
        })
        .create()
}

#[laravel::test(app = app_with_a_broken_listener)]
async fn a_broken_listener_does_not_fail_the_operation(app: Application) -> laravel::Result<()> {
    let machine = Machine::new().await?;

    let removal = deploys::start(
        &machine.service,
        deploys::Action::Remove { volumes: false },
        machine.hub(&app),
    )
    .await?;
    until(async || Ok(Deployment::find(removal.id).await?.is_none())).await?;

    app.assert_model_missing(&machine.service).await;

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_busy_database_takes_no_second_operation(app: Application) -> laravel::Result<()> {
    let machine = Machine::new().await?;
    std::fs::write(machine.dir.join("hold"), "")?;
    let mut database = managed_database(&machine).await?;
    // Another request read the row while it was still idle...
    let mut stale = Database::find_or_fail(database.id).await?;

    databases::start(&mut database, databases::Action::Deploy, machine.hub(&app)).await?;
    databases::start(
        &mut stale,
        databases::Action::Remove { volume: true },
        machine.hub(&app),
    )
    .await?;
    std::fs::remove_file(machine.dir.join("hold"))?;
    until(async || {
        let row = Database::find(database.id).await?;
        Ok(row.is_none_or(|row| !databases::is_busy(&row)))
    })
    .await?;

    let row = Database::find(database.id).await?.expect("the removal never started");
    assert_eq!(row.status, "running", "{:?}", row.log);
    assert!(!machine.calls().iter().any(|call| call.starts_with("volume rm")));

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn of_two_requests_at_once_only_one_gets_the_database(app: Application) -> laravel::Result<()> {
    let machine = Machine::new().await?;
    std::fs::write(machine.dir.join("hold"), "")?;
    let mut database = managed_database(&machine).await?;
    let mut same = Database::find_or_fail(database.id).await?;

    let (deploy, removal) = tokio::join!(
        databases::start(&mut database, databases::Action::Deploy, machine.hub(&app)),
        databases::start(&mut same, databases::Action::Remove { volume: true }, machine.hub(&app)),
    );
    let (deploy, removal) = (deploy?, removal?);

    assert_ne!(deploy, removal, "exactly one of them starts");
    let status = Database::find_or_fail(database.id).await?.status;
    assert_eq!(status, if deploy { "deploying" } else { "removing" });

    Ok(())
}

/// A deploy that ends while a removal has the database must not take the removal's status for
/// its own and delete the record.
#[laravel::test(app = crate::hub)]
async fn a_deploy_does_not_end_the_removal_that_took_over(app: Application) -> laravel::Result<()> {
    let machine = Machine::new().await?;
    std::fs::write(machine.dir.join("hold"), "")?;
    let mut database = managed_database(&machine).await?;

    databases::start(&mut database, databases::Action::Deploy, machine.hub(&app)).await?;
    until(async || Ok(machine.calls().iter().any(|call| call.starts_with("volume create")))).await?;
    let removal = operations::runner();
    update!(database {
        status: "removing",
        runner: Some(removal.clone()),
    })
    .await?;
    std::fs::remove_file(machine.dir.join("hold"))?;
    laravel::task::sleep(Duration::from_millis(500)).await;

    let row = Database::find(database.id)
        .await?
        .expect("the removal has not finished");
    assert_eq!(row.status, "removing");
    assert_eq!(row.runner, Some(removal));

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_database_operation_that_was_given_up_stops(app: Application) -> laravel::Result<()> {
    let machine = Machine::new().await?;
    std::fs::write(machine.dir.join("hold"), "")?;
    let mut database = managed_database(&machine).await?;

    databases::start(&mut database, databases::Action::Deploy, machine.hub(&app)).await?;
    until(async || Ok(machine.calls().iter().any(|call| call.starts_with("volume create")))).await?;
    update!(database { status: "failed" }).await?;
    std::fs::remove_file(machine.dir.join("hold"))?;
    laravel::task::sleep(Duration::from_millis(500)).await;

    assert_eq!(Database::find_or_fail(database.id).await?.status, "failed");
    assert!(
        !machine.calls().iter().any(|call| call.starts_with("run ")),
        "{:?}",
        machine.calls()
    );

    Ok(())
}

/// The runner was silent for minutes, but its heartbeat came back between the moment recovery
/// read the row and the moment it fails it.
#[laravel::test(app = crate::hub)]
async fn an_operation_that_resumed_is_not_given_up(_app: Application) -> laravel::Result<()> {
    let machine = Machine::new().await?;
    let silent = laravel::now().timestamp() - 5.minutes();
    destination().await?;
    create!(RecoveryKey { recipient: "age1test" }).await?;
    let mut database = managed_database(&machine).await?;

    update!(database {
        status: "deploying",
        runner: Some("cli-the-scheduler".to_owned()),
        heartbeat_at: silent,
    })
    .await?;
    let mut seen = Database::find_or_fail(database.id).await?;
    update!(database {
        heartbeat_at: laravel::now()
    })
    .await?;
    databases::recover(&mut seen).await?;
    assert_eq!(Database::find_or_fail(database.id).await?.status, "deploying");

    let mut deployment = create!(Deployment {
        service: &machine.service,
        status: "running",
        runner: "cli-the-scheduler",
        heartbeat_at: silent,
    })
    .await?;
    let seen = Deployment::find_or_fail(deployment.id).await?;
    update!(deployment {
        heartbeat_at: laravel::now()
    })
    .await?;
    assert!(!deploys::give_up(seen).await?);
    assert_eq!(Deployment::find_or_fail(deployment.id).await?.status, "running");

    let mut backup = backups::create(&machine.service, "schedule").await?;
    update!(backup { heartbeat_at: silent }).await?;
    let seen = Backup::find_or_fail(backup.id).await?;
    update!(backup {
        heartbeat_at: laravel::now()
    })
    .await?;
    assert!(!backups::give_up(seen).await?);
    assert_eq!(Backup::find_or_fail(backup.id).await?.status, "queued");

    let mut backup = database_backups::create(&database, "schedule").await?;
    update!(backup { heartbeat_at: silent }).await?;
    let seen = DatabaseBackup::find_or_fail(backup.id).await?;
    update!(backup {
        heartbeat_at: laravel::now()
    })
    .await?;
    assert!(!database_backups::give_up(seen).await?);
    assert_eq!(DatabaseBackup::find_or_fail(backup.id).await?.status, "queued");

    let mut backup = hub_backups::create("schedule").await?;
    update!(backup { heartbeat_at: silent }).await?;
    let seen = HubBackup::find_or_fail(backup.id).await?;
    update!(backup {
        heartbeat_at: laravel::now()
    })
    .await?;
    assert!(!hub_backups::give_up(seen).await?);
    assert_eq!(HubBackup::find_or_fail(backup.id).await?.status, "queued");

    // Without another sign of life it is given up, also one from before there were runners...
    update!(backup {
        runner: None,
        heartbeat_at: None,
    })
    .await?;
    let seen = HubBackup::find_or_fail(backup.id).await?;
    assert!(hub_backups::give_up(seen).await?);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn an_operation_given_up_before_it_started_does_not_start(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let machine = Machine::new().await?;
    destination().await?;
    let mut backup = backups::create(&machine.service, "schedule").await?;
    update!(backup { status: "failed" }).await?;
    let deployment = create!(Deployment {
        service: &machine.service,
        action: "stop",
        status: "failed",
        runner: deploys::runner(),
    })
    .await?;

    backups::run(backup.id, machine.hub(&app)).await?;
    deploys::running(deployment.id, deploys::Action::Stop, machine.hub(&app)).await?;

    assert_eq!(Backup::find_or_fail(backup.id).await?.status, "failed");
    assert_eq!(Deployment::find_or_fail(deployment.id).await?.status, "failed");
    assert_eq!(Service::find_or_fail(machine.service.id).await?.status, "running");
    assert!(machine.calls().is_empty(), "{:?}", machine.calls());

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_backup_that_was_given_up_starts_its_containers_and_uploads_nothing(app: Application) -> laravel::Result<()> {
    let http = client::fake();
    let machine = Machine::new().await?;
    destination().await?;
    std::fs::write(machine.dir.join("hold"), "")?;

    let backup = backups::start(&machine.service, "schedule", machine.hub(&app))
        .await?
        .expect("nothing else is going on");
    until(async || Ok(machine.calls().iter().any(|call| call.contains(" --create ")))).await?;
    backups::give_up(Backup::find_or_fail(backup.id).await?).await?;
    std::fs::remove_file(machine.dir.join("hold"))?;
    let last_start = format!("start {}", machine.container("db"));
    until(async || Ok(machine.calls().contains(&last_start))).await?;
    laravel::task::sleep(Duration::from_millis(500)).await;

    let backup = Backup::find_or_fail(backup.id).await?;
    assert_eq!(backup.status, "failed");
    assert_eq!(backup.volumes, None);
    let copy = BackupCopy::query().first().await?.expect("one copy per destination");
    assert_eq!(copy.status, "failed");
    assert!(http.sent().is_empty());
    assert!(machine.calls().contains(&format!("start {}", machine.container("web"))));

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_deploy_that_was_given_up_stops_and_leaves_its_successor_alone(app: Application) -> laravel::Result<()> {
    let machine = Machine::new().await?;
    let service = &machine.service;
    std::fs::write(machine.dir.join("hold"), "")?;

    let deployment = deploys::start(service, deploys::Action::Deploy, machine.hub(&app)).await?;
    until(async || Ok(machine.calls().iter().any(|call| call.starts_with("volume create")))).await?;
    deploys::give_up(Deployment::find_or_fail(deployment.id).await?).await?;
    let successor = create!(Deployment {
        service: service,
        status: "running",
        runner: "cli-the-scheduler",
        heartbeat_at: laravel::now(),
    })
    .await?;
    let waiting = deploys::start_or_wait(service, machine.hub(&app)).await?;
    std::fs::remove_file(machine.dir.join("hold"))?;
    laravel::task::sleep(Duration::from_millis(500)).await;

    assert_eq!(Deployment::find_or_fail(deployment.id).await?.status, "failed");
    assert_eq!(Deployment::find_or_fail(successor.id).await?.status, "running");
    assert_eq!(Deployment::find_or_fail(waiting.id).await?.status, "waiting");
    assert!(
        !machine.calls().iter().any(|call| call.starts_with("run ")),
        "{:?}",
        machine.calls()
    );

    Ok(())
}

/// Holds the backup in the middle of archiving, gives its row up, and lets `successor` act before
/// the archive is done.
async fn backup_given_up_while(
    app: &Application,
    machine: &Machine,
    successor: impl AsyncFnOnce() -> laravel::Result<()>,
) -> laravel::Result<()> {
    if !backups::has_destinations().await? {
        destination().await?;
    }
    std::fs::write(machine.dir.join("hold"), "")?;
    let backup = backups::create(&machine.service, "schedule").await?;
    let running = backups::run(backup.id, machine.hub(app));
    let meanwhile = async {
        until(async || Ok(machine.calls().iter().any(|call| call.contains(" --create ")))).await?;
        assert!(backups::give_up(Backup::find_or_fail(backup.id).await?).await?);
        successor().await?;
        std::fs::remove_file(machine.dir.join("hold"))?;
        Ok(())
    };

    tokio::try_join!(running, meanwhile)?;
    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_backup_that_was_given_up_leaves_a_service_that_was_stopped_since_alone(
    app: Application,
) -> laravel::Result<()> {
    let _http = client::fake();
    let machine = Machine::new().await?;

    backup_given_up_while(&app, &machine, async || {
        let stop = deploys::start(&machine.service, deploys::Action::Stop, machine.hub(&app)).await?;
        until(async || Ok(Deployment::find_or_fail(stop.id).await?.finished_at.is_some())).await
    })
    .await?;

    assert_eq!(Service::find_or_fail(machine.service.id).await?.status, "stopped");
    let calls = machine.calls();
    assert!(!calls.iter().any(|call| call.starts_with("start ")), "{calls:?}");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_backup_that_was_given_up_starts_nothing_while_another_one_archives(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let machine = Machine::new().await?;
    let second = OnceLock::new();
    let starts = || machine.calls().iter().filter(|call| call.starts_with("start ")).count();

    let first = backup_given_up_while(&app, &machine, async || {
        let mut backup = backups::create(&machine.service, "manual").await?;
        update!(backup { status: "running" }).await?;
        second.set(backup).unwrap();
        Ok(())
    });
    let archiving = async {
        until(async || Ok(second.get().is_some() && !machine.dir.join("hold").exists())).await?;
        laravel::task::sleep(Duration::from_millis(500)).await;
        assert_eq!(starts(), 0, "{:?}", machine.calls());

        let mut backup = second.get().unwrap().clone();
        update!(backup { status: "failed" }).await
    };
    tokio::try_join!(first, archiving)?;

    assert_eq!(starts(), 2, "{:?}", machine.calls());

    Ok(())
}

/// The second backup finds the containers down, so it doesn't start them itself.
#[laravel::test(app = crate::hub)]
async fn what_a_given_up_backup_stopped_runs_again_while_its_successor_uploads(
    app: Application,
) -> laravel::Result<()> {
    let s3 = SlowServer::new("/backups/", |_| Vec::new()).await?;
    let machine = Machine::new().await?;
    destination_at("near", &s3.url).await?;
    let second = OnceLock::new();

    backup_given_up_while(&app, &machine, async || {
        let ps = std::fs::read_to_string(machine.dir.join("ps"))?;
        std::fs::write(machine.dir.join("ps"), ps.replace("running", "exited"))?;
        let backup = backups::start(&machine.service, "manual", machine.hub(&app)).await?;
        second.set(backup.expect("the first was given up").id).unwrap();
        Ok(())
    })
    .await?;

    let second = *second.get().unwrap();
    for name in ["db", "web"] {
        let start = format!("start {}", machine.container(name));
        assert!(machine.calls().contains(&start), "{:?}", machine.calls());
    }
    s3.until_asked_for("/backups/").await?;
    assert_eq!(Backup::find_or_fail(second).await?.status, "running");
    s3.release();
    until(async || Ok(Backup::find_or_fail(second).await?.status == "succeeded")).await
}

const FIRST_COMMIT: &str = "1111111111111111111111111111111111111111";
const SECOND_COMMIT: &str = "2222222222222222222222222222222222222222";

/// A Forgejo whose branch moved to `SECOND_COMMIT`, with a Compose file that builds its image.
fn git_answer(request: &str) -> Vec<u8> {
    if request.contains("/commits") {
        json!([{ "sha": SECOND_COMMIT }]).to_string().into_bytes()
    } else if request.contains("/raw/") {
        b"services:\n  web:\n    build: .\n".to_vec()
    } else {
        EMPTY_ARCHIVE.to_vec()
    }
}

async fn deploys_from(git: &SlowServer, service: &Service) -> laravel::Result<()> {
    let provider = create!(GitProvider {
        name: "Home",
        kind: "forgejo",
        base_url: &git.url,
        account: "egor",
        token: "fj-token",
    })
    .await?;
    let mut service = Service::find_or_fail(service.id).await?;
    update!(service {
        git_provider_id: Some(provider.id),
        repository: Some("egor/blog".to_owned()),
        branch: Some("main".to_owned()),
        compose_path: Some("compose.yaml".to_owned()),
        commit: Some(FIRST_COMMIT.to_owned()),
    })
    .await
}

#[laravel::test(app = crate::hub)]
async fn a_deploy_given_up_while_it_fetches_leaves_the_service_as_it_is(app: Application) -> laravel::Result<()> {
    let git = SlowServer::new("/raw/", git_answer).await?;
    let machine = Machine::new().await?;
    deploys_from(&git, &machine.service).await?;
    let deployment = create!(Deployment {
        service: &machine.service,
        status: "queued",
        runner: deploys::runner(),
    })
    .await?;

    let running = deploys::running(deployment.id, deploys::Action::Deploy, machine.hub(&app));
    tokio::try_join!(running, async {
        git.until_asked_for("/raw/").await?;
        assert!(deploys::give_up(Deployment::find_or_fail(deployment.id).await?).await?);
        git.release();
        Ok(())
    })?;

    let service = Service::find_or_fail(machine.service.id).await?;
    assert_eq!(service.commit.as_deref(), Some(FIRST_COMMIT));
    assert_eq!(service.compose, COMPOSE);
    assert!(machine.calls().is_empty(), "{:?}", machine.calls());

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_deploy_given_up_while_it_downloads_leaves_its_successors_source_alone(
    app: Application,
) -> laravel::Result<()> {
    let git = SlowServer::new("/archive/", git_answer).await?;
    let machine = Machine::new().await?;
    deploys_from(&git, &machine.service).await?;
    let deployment = create!(Deployment {
        service: &machine.service,
        status: "queued",
        runner: deploys::runner(),
    })
    .await?;
    let theirs = PathBuf::from(machine.hub(&app).data_dir)
        .join("builds")
        .join(&machine.service.app_name)
        .join("source.tar.gz");

    let running = deploys::running(deployment.id, deploys::Action::Deploy, machine.hub(&app));
    tokio::try_join!(running, async {
        git.until_asked_for("/archive/").await?;
        assert!(deploys::give_up(Deployment::find_or_fail(deployment.id).await?).await?);
        std::fs::create_dir_all(theirs.parent().unwrap())?;
        std::fs::write(&theirs, "the successor's")?;
        git.release();
        Ok(())
    })?;

    assert_eq!(std::fs::read_to_string(&theirs)?, "the successor's");
    let calls = machine.calls();
    let only_looks = |call: &String| call.starts_with("ps ") || call.starts_with("image inspect ");
    assert!(calls.iter().all(only_looks), "{calls:?}");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_hub_backup_given_up_while_it_uploads_does_not_become_the_latest(app: Application) -> laravel::Result<()> {
    let s3 = SlowServer::new(".tar.gz.age", |_| Vec::new()).await?;
    let machine = Machine::new().await?;
    destination_at("near", &s3.url).await?;
    destination_at("far", &format!("{}/far", s3.url)).await?;
    create!(RecoveryKey {
        recipient: &hub_ops::bundle::generate_recovery_key().recipient
    })
    .await?;
    let workdir = machine.dir.join("work");
    std::fs::create_dir_all(workdir.join("stage"))?;
    std::fs::create_dir_all(machine.dir.join("data"))?;
    std::fs::write(workdir.join("stage/database.sqlite"), "sqlite bytes")?;
    let (backup, hub, mut log) = (hub_backups::create("schedule").await?, machine.hub(&app), String::new());

    let (stored, meanwhile) = tokio::join!(
        hub_backups::seal_and_store(&backup, &hub, &workdir, "database.sqlite", &mut log),
        async {
            s3.until_asked_for(".tar.gz.age").await?;
            assert!(hub_backups::give_up(HubBackup::find_or_fail(backup.id).await?).await?);
            s3.release();
            Ok::<_, laravel::Error>(())
        }
    );
    meanwhile?;

    assert_eq!(stored, Err(operations::LOST.to_owned()));
    let asked = s3.asked();
    assert_eq!(asked.len(), 1, "only the upload it was in the middle of: {asked:?}");

    Ok(())
}

/// Its removal deletes what the storage has by then, not what is still on its way there.
#[laravel::test(app = crate::hub)]
async fn a_backup_leaves_nothing_in_the_storage_when_its_service_is_removed(app: Application) -> laravel::Result<()> {
    let s3 = SlowServer::new(".tar.gz", |_| Vec::new()).await?;
    let machine = Machine::new().await?;
    destination_at("garage", &s3.url).await?;

    let backup = backups::start(&machine.service, "manual", machine.hub(&app))
        .await?
        .unwrap();
    s3.until_asked_for(".tar.gz").await?;
    machine.service.clone().delete().await?;
    s3.release();

    for file in ["manifest.json", "data.tar.gz"] {
        until(async || {
            let is_deleted = |request: &String| {
                request.starts_with("DELETE") && request.contains(&backup.prefix) && request.contains(file)
            };
            Ok(s3.asked().iter().any(is_deleted))
        })
        .await?;
    }

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_restore_given_up_while_it_downloads_removes_nothing(app: Application) -> laravel::Result<()> {
    let s3 = SlowServer::new(".tar.gz", |_| EMPTY_ARCHIVE.to_vec()).await?;
    let machine = Machine::new().await?;
    destination_at("garage", &s3.url).await?;
    let backup = stored_backup(&machine.service).await?;

    let restore = restores::restore(&backup, None, Level::Slight, machine.hub(&app)).await?;
    s3.until_asked_for(".tar.gz").await?;
    assert!(deploys::give_up(Deployment::find_or_fail(restore.id).await?).await?);
    s3.release();
    laravel::task::sleep(Duration::from_millis(500)).await;

    assert_eq!(machine.calls(), [""; 0]);
    app.assert_database_count("deployments", 1).await;

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_restore_given_up_between_two_volumes_leaves_the_second_alone(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("10.213.7.2:3900/*", client::response().body(EMPTY_ARCHIVE));
    let mut machine = Machine::new().await?;
    let two = COMPOSE.replace("mysql']", "mysql', 'more:/more']") + "  more:\n";
    let service = &mut machine.service;
    update!(service { compose: two }).await?;
    destination().await?;
    let backup = stored_backup(&machine.service).await?;
    assert_eq!(backup.volume_names().len(), 2);
    std::fs::write(machine.dir.join("hold"), "")?;

    let restore = restores::restore(&backup, None, Level::Slight, machine.hub(&app)).await?;
    until(async || Ok(machine.was_asked(UNPACKS))).await?;
    assert!(deploys::give_up(Deployment::find_or_fail(restore.id).await?).await?);
    std::fs::remove_file(machine.dir.join("hold"))?;
    laravel::task::sleep(Duration::from_millis(500)).await;

    let calls = machine.calls();
    let unpacked = calls.iter().filter(|call| call.contains(UNPACKS)).count();
    assert_eq!(unpacked, 1, "{calls:?}");
    assert!(!machine.was_asked(SWAPS), "{calls:?}");
    app.assert_database_count("deployments", 1).await;

    Ok(())
}

/// Nothing of the present data was replaced, so all of it goes on as it was.
#[laravel::test(app = crate::hub)]
async fn a_restore_that_fails_before_the_swap_changes_nothing(app: Application) -> laravel::Result<()> {
    destination().await?;
    let holding = |bytes: &'static [u8]| client::fake().with("10.213.7.2:3900/*", client::response().body(bytes));

    for (what, bytes, refused, room, says, stops) in [
        (
            "no download",
            b"".as_slice(),
            "",
            "",
            "No destination could provide",
            false,
        ),
        (
            "a damaged archive",
            &EMPTY_ARCHIVE[..20],
            "",
            "",
            "The archive can't be used",
            false,
        ),
        (
            "no container list",
            EMPTY_ARCHIVE,
            "label=rizzy.stack",
            "",
            "refused by the test",
            false,
        ),
        (
            "a stop that fails",
            EMPTY_ARCHIVE,
            "stop ",
            "",
            "refused by the test",
            true,
        ),
        (
            "a full disk",
            FULL_ARCHIVE.as_slice(),
            "",
            "4095",
            "This machine has 4.0 KiB left",
            true,
        ),
        ("no unpacking", EMPTY_ARCHIVE, UNPACKS, "", "was not unpacked", true),
    ] {
        let _http = match what {
            "no download" => client::fake().with("10.213.7.2:3900/*", client::failed_connection()),
            _ => holding(bytes),
        };
        let machine = Machine::new().await?;
        let backup = stored_backup(&machine.service).await?;
        std::fs::write(
            machine.dir.join("refuse"),
            if refused.is_empty() {
                String::new()
            } else {
                format!("{refused}\n")
            },
        )?;
        if !room.is_empty() {
            std::fs::write(machine.dir.join("room"), room)?;
        }

        let restore = restores::restore(&backup, None, Level::Slight, machine.hub(&app)).await?;
        until(async || Ok(Deployment::find_or_fail(restore.id).await?.finished_at.is_some())).await?;

        let restore = Deployment::find_or_fail(restore.id).await?;
        let log = restore.log.unwrap_or_default();
        assert_eq!(
            (restore.status.as_str(), restore.changed),
            ("failed", Some(false)),
            "{what}: {log}"
        );
        assert!(
            log.contains("Nothing was changed") && log.contains(says),
            "{what}: {log}"
        );
        assert_eq!(
            Service::find_or_fail(machine.service.id).await?.status,
            "running",
            "{what}"
        );
        assert!(!machine.was_asked(SWAPS), "{what}");
        assert!(
            !machine
                .calls()
                .iter()
                .any(|call| call.starts_with("rm ") || call.starts_with("volume rm")),
            "{what}"
        );
        for container in ["db", "web"] {
            let started = machine
                .calls()
                .contains(&format!("start {}", machine.container(container)));
            let stopped = machine
                .calls()
                .iter()
                .any(|call| *call == format!("stop {}", machine.container(container)));
            assert_eq!(started, stopped, "{what}: {container}");
        }
        assert_eq!(machine.was_asked("stop "), stops, "{what}");
    }

    Ok(())
}

/// The data is whole, so what waited for the restore may deploy.
#[laravel::test(app = crate::hub)]
async fn a_deploy_that_waited_starts_after_a_restore_that_changed_nothing(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("10.213.7.2:3900/*", client::response().body(EMPTY_ARCHIVE));
    let machine = Machine::new().await?;
    destination().await?;
    let backup = stored_backup(&machine.service).await?;
    std::fs::write(machine.dir.join("hold"), "")?;
    std::fs::write(machine.dir.join("refuse"), format!("{UNPACKS}\n"))?;

    let restore = restores::restore(&backup, None, Level::Slight, machine.hub(&app)).await?;
    let waiting = deploys::start_or_wait(&machine.service, machine.hub(&app)).await?;
    std::fs::remove_file(machine.dir.join("hold"))?;
    until(async || Ok(Deployment::find_or_fail(waiting.id).await?.finished_at.is_some())).await?;

    assert_eq!(Deployment::find_or_fail(restore.id).await?.status, "failed");
    let log = Deployment::find_or_fail(waiting.id).await?.log.unwrap_or_default();
    assert!(!log.contains("restore before this deploy failed"), "{log}");
    assert!(machine.was_asked("create "), "{log}");

    Ok(())
}

/// Until the files are replaced the containers are only stopped, and only then are they removed.
#[laravel::test(app = crate::hub)]
async fn a_restore_replaces_the_files_once_all_of_them_are_unpacked(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("10.213.7.2:3900/*", client::response().body(EMPTY_ARCHIVE));
    let mut machine = Machine::new().await?;
    let two = COMPOSE.replace("mysql']", "mysql', 'more:/more']") + "  more:\n";
    let service = &mut machine.service;
    update!(service { compose: two }).await?;
    destination().await?;
    let backup = stored_backup(&machine.service).await?;

    let restore = restores::restore(&backup, None, Level::Slight, machine.hub(&app)).await?;
    until(async || Ok(Deployment::find_or_fail(restore.id).await?.finished_at.is_some())).await?;
    let restore = Deployment::find_or_fail(restore.id).await?;
    assert_eq!(restore.status, "succeeded", "{:?}", restore.log);

    let steps: Vec<&str> = machine
        .calls()
        .iter()
        .filter_map(|call| {
            [("stop ", "stop"), ("rm --force", "remove")]
                .iter()
                .find(|(start, _)| call.starts_with(start))
                .map(|(_, step)| *step)
                .or_else(|| call.contains(UNPACKS).then_some("unpack"))
                .or_else(|| call.contains(SWAPS).then_some("swap"))
        })
        .take(8)
        .collect();
    assert_eq!(
        steps,
        ["stop", "stop", "unpack", "unpack", "swap", "swap", "remove", "remove"]
    );
    let follow_up = Deployment::query()
        .filter(Deployment::action.eq("deploy"))
        .first()
        .await?
        .expect("recorded before the restore ended");
    assert_eq!(follow_up.trigger.as_deref(), Some("restore"));

    Ok(())
}

/// A database that can't stay up is the likeliest reason to restore. Its engine would start it on the
/// files while they are replaced.
#[laravel::test(app = crate::hub)]
async fn a_container_that_keeps_crashing_is_stopped_before_its_volume_is_touched(
    app: Application,
) -> laravel::Result<()> {
    let _http = client::fake().with("10.213.7.2:3900/*", client::response().body(EMPTY_ARCHIVE));
    destination().await?;
    let look = |machine: &Machine, state: &str, restarts: i64| {
        json!([{ "Id": "1", "Names": [machine.container("db")], "Image": "mariadb", "Restarts": restarts, "State": state }])
            .to_string()
    };

    // Docker has a word for it. Podman shows it down, and a moment later started once more.
    for (state, next) in [
        ("restarting", None),
        ("exited", Some("running")),
        ("exited", Some("exited")),
    ] {
        for action in ["restore", "backup"] {
            let machine = Machine::new().await?;
            std::fs::write(machine.dir.join("ps"), look(&machine, state, 4))?;
            if let Some(next) = next {
                std::fs::write(machine.dir.join("crashing"), look(&machine, next, 5))?;
            }
            let touches = if action == "restore" {
                let backup = stored_backup(&machine.service).await?;
                let restore = restores::restore(&backup, None, Level::Slight, machine.hub(&app)).await?;
                until(async || Ok(Deployment::find_or_fail(restore.id).await?.finished_at.is_some())).await?;
                UNPACKS
            } else {
                let backup = backups::start(&machine.service, "manual", machine.hub(&app))
                    .await?
                    .unwrap();
                until(async || Ok(Backup::find_or_fail(backup.id).await?.finished_at.is_some())).await?;
                "--create"
            };

            let calls = machine.calls();
            let stop = format!("stop {}", machine.container("db"));
            let stopped = calls.iter().position(|call| *call == stop);
            let touched = calls.iter().position(|call| call.contains(touches));
            assert!(
                stopped.is_some() && touched.is_some() && stopped < touched,
                "{action}, {state} then {next:?}: {calls:?}"
            );
        }
    }

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_restore_goes_on_to_the_next_storage_when_a_copy_is_damaged(app: Application) -> laravel::Result<()> {
    destination().await?;
    let mut second = destination_at("nas", "http://10.213.7.3:3900").await?;
    update!(second { priority: 1 }).await?;
    let whole = EMPTY_ARCHIVE;

    for (what, first, second, status) in [
        ("cut off", &whole[..20], whole, "succeeded"),
        ("of another size", FULL_ARCHIVE.as_slice(), whole, "succeeded"),
        ("both damaged", &whole[..20], &whole[..20], "failed"),
    ] {
        let _http = client::fake()
            .with("10.213.7.2:3900/*", client::response().body(first))
            .with("10.213.7.3:3900/*", client::response().body(second));
        let machine = Machine::new().await?;
        let mut backup = stored_backup(&machine.service).await?;
        let mut identity = Identity::of_saved(&machine.service).await?.unwrap();
        identity.volumes[0].size = whole.len() as u64;
        update!(backup {
            identity: Some(db::Json(identity))
        })
        .await?;

        let restore = restores::restore(&backup, None, Level::Slight, machine.hub(&app)).await?;
        until(async || Ok(Deployment::find_or_fail(restore.id).await?.finished_at.is_some())).await?;

        let restore = Deployment::find_or_fail(restore.id).await?;
        let log = restore.log.unwrap_or_default();
        assert_eq!(restore.status, status, "{what}: {log}");
        assert!(log.contains("▸ Download from nas"), "{what}: {log}");
        if status == "failed" {
            assert!(
                log.contains("No destination has a whole copy of this backup. garage: "),
                "{log}"
            );
            assert!(!machine.was_asked("stop "), "{log}");
        }
    }

    Ok(())
}

/// The hub died while it downloaded: nothing was stopped, so the service runs.
#[laravel::test(app = crate::hub)]
async fn a_restore_cut_off_before_it_stopped_anything_leaves_the_service_running(
    app: Application,
) -> laravel::Result<()> {
    let machine = Machine::new().await?;
    for (action, status, changed) in [("deploy", "succeeded", true), ("restore", "running", false)] {
        create!(Deployment {
            service: &machine.service,
            action,
            status,
            runner: "web-gone",
            changed,
        })
        .await?;
    }

    app.travel(3.minutes());
    deploys::recover().await?;
    assert_eq!(Service::find_or_fail(machine.service.id).await?.status, "running");

    Ok(())
}

/// Somebody saves another Compose file after the restore was agreed to.
#[laravel::test(app = crate::hub)]
async fn a_restore_stops_when_the_service_no_longer_fits(app: Application) -> laravel::Result<()> {
    let s3 = SlowServer::new(".tar.gz", |_| EMPTY_ARCHIVE.to_vec()).await?;
    let mut machine = Machine::new().await?;
    destination_at("garage", &s3.url).await?;
    let backup = stored_backup(&machine.service).await?;

    let restore = restores::restore(&backup, None, Level::Slight, machine.hub(&app)).await?;
    s3.until_asked_for(".tar.gz").await?;
    let service = &mut machine.service;
    update!(service {
        compose: COMPOSE.replace("data:", "other:")
    })
    .await?;
    s3.release();
    until(async || Ok(Deployment::find_or_fail(restore.id).await?.finished_at.is_some())).await?;

    let restore = Deployment::find_or_fail(restore.id).await?;
    let log = restore.log.unwrap_or_default();
    assert_eq!((restore.status.as_str(), restore.changed), ("failed", Some(false)));
    assert!(
        log.contains(
            "Nothing was changed: Wiki was changed since this restore was agreed to. The backup has the volume `data`"
        ),
        "{log}"
    );
    assert!(!machine.was_asked("stop ") && !machine.was_asked(UNPACKS), "{log}");

    Ok(())
}

/// Two services of the machine `on`, `None` for the hub's own: one is stopped and held port 8095, the
/// name of the other leads to 8096.
async fn neighbours(project_id: u64, on: &Server, served_by: &Proxy) -> laravel::Result<()> {
    let service = async |name: &str, port: &str| {
        create!(Service {
            project_id,
            server_id: on.placement(),
            name,
            app_name: Service::app_name_for(name),
            compose: format!("services:\n  web:\n    image: x\n    ports: ['{port}:80']\n"),
        })
        .await
    };
    let blog = service(&format!("Blog of {}", on.name), "8095").await?;
    for (action, compose) in [("deploy", Some(blog.compose.clone())), ("stop", None)] {
        create!(Deployment {
            service: &blog,
            server_id: blog.server_id,
            action,
            status: "succeeded",
            compose,
        })
        .await?;
    }
    let notes = service(&format!("Notes of {}", on.name), "8096").await?;
    create!(ServiceDomain {
        service_id: Some(notes.id),
        proxy: served_by,
        hostname: format!("notes-{}.lan", on.name),
        protocol: "http",
        scope: "lan",
        port: 8096,
        public_port: 443,
    })
    .await
    .map(drop)
}

fn on_port(port: u16) -> String {
    COMPOSE.replace("nginx:1.27\n", &format!("nginx:1.27\n    ports: ['{port}:80']\n"))
}

/// By the time of its deploy a restore has removed the containers, so it asks before that.
#[laravel::test(app = crate::hub)]
async fn a_restore_whose_deploy_would_be_refused_stops_nothing(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("10.213.7.2:3900/*", client::response().body(EMPTY_ARCHIVE));
    destination().await?;
    let server = async |name: &str, wg_address: &str, local: bool| {
        create!(Server {
            name,
            host: format!("{name}.operations.test"),
            username: "podman",
            public_key: "",
            wg_address: Some(wg_address),
            local,
        })
        .await
    };
    let (home, nas) = (
        server("home", "10.213.7.5", true).await?,
        server("nas", "10.213.7.6", false).await?,
    );
    let proxy = create!(Proxy { server: &home }).await?;
    let project = create!(Project { name: "Garden" }).await?;
    neighbours(project.id, &home, &proxy).await?;
    neighbours(project.id, &nas, &proxy).await?;

    for port in [8095, 8096] {
        for on in [&home, &nas] {
            let name = &on.name;
            let sentence = match port {
                8095 => format!(
                    "belongs to Blog of {name}. Blog of {name} is stopped and keeps the port until you change it there"
                ),
                _ => format!("belongs to Notes of {name}: its name notes-{name}.lan leads there."),
            };
            let mut machine = Machine::new().await?;
            let service = &mut machine.service;
            update!(service { compose: on_port(port) }).await?;
            let backup = stored_backup(&machine.service).await?;
            let onto = on.placement().map(|_| on);

            let restore = restores::restore(&backup, onto, Level::Slight, machine.hub(&app)).await?;
            until(async || Ok(Deployment::find_or_fail(restore.id).await?.finished_at.is_some())).await?;

            let restore = Deployment::find_or_fail(restore.id).await?;
            let log = restore.log.unwrap_or_default();
            assert_eq!(
                (restore.status.as_str(), restore.changed),
                ("failed", Some(false)),
                "{log}"
            );
            assert!(
                log.contains(&format!("Nothing was changed: Port {port} on {name} {sentence}")),
                "{log}"
            );
            assert!(!log.contains("Download"), "nobody waits for that in vain: {log}");
            assert!(
                !machine.was_asked("stop ") && !machine.was_asked("rm "),
                "{:?}",
                machine.calls()
            );
            let service = Service::find_or_fail(machine.service.id).await?;
            assert_eq!((service.status.as_str(), service.server_id), ("running", None));
        }
    }

    // Nor does it help that the service had the port there itself, before it moved to another machine.
    let mut machine = Machine::new().await?;
    let service = &mut machine.service;
    update!(service {
        compose: on_port(8095),
        server_id: Some(nas.id),
    })
    .await?;
    for server_id in [None, Some(nas.id)] {
        create!(Deployment {
            service: &machine.service,
            server_id,
            action: "deploy",
            status: "succeeded",
            compose: Some(on_port(8095)),
        })
        .await?;
    }
    let backup = stored_backup(&machine.service).await?;
    let restore = restores::restore(&backup, None, Level::Slight, machine.hub(&app)).await?;
    until(async || Ok(Deployment::find_or_fail(restore.id).await?.finished_at.is_some())).await?;
    let log = Deployment::find_or_fail(restore.id).await?.log.unwrap_or_default();
    assert!(
        log.contains("Nothing was changed: Port 8095 on home belongs to Blog of home."),
        "{log}"
    );
    let service = Service::find_or_fail(machine.service.id).await?;
    assert_eq!(service.server_id, Some(nas.id));

    // A port nobody has is no obstacle.
    let mut machine = Machine::new().await?;
    let service = &mut machine.service;
    update!(service { compose: on_port(8097) }).await?;
    let backup = stored_backup(&machine.service).await?;
    let restore = restores::restore(&backup, None, Level::Slight, machine.hub(&app)).await?;
    until(async || Ok(Deployment::find_or_fail(restore.id).await?.finished_at.is_some())).await?;
    assert_eq!(Deployment::find_or_fail(restore.id).await?.status, "succeeded");

    Ok(())
}

/// Its names go with the service, and T3 Code moves to the address of the machine it comes to.
#[laravel::test(app = crate::hub)]
async fn a_restore_onto_another_machine_asks_for_what_its_service_needs_there(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("10.213.7.2:3900/*", client::response().body(EMPTY_ARCHIVE));
    destination().await?;
    let server = async |name: &str, wg_address: &str, local: bool| {
        create!(Server {
            name,
            host: format!("{name}.operations.test"),
            username: "podman",
            public_key: "",
            wg_address: Some(wg_address),
            local,
        })
        .await
    };
    let (home, nas) = (
        server("home", "10.213.7.5", true).await?,
        server("nas", "10.213.7.6", false).await?,
    );
    let proxy = create!(Proxy { server: &home }).await?;
    // Older than any name on the other machine.
    let mut machine = Machine::new().await?;
    let mut wiki = create!(ServiceDomain {
        service_id: Some(machine.service.id),
        proxy: &proxy,
        hostname: "wiki.lan",
        protocol: "http",
        scope: "lan",
        port: 8095,
        public_port: 443,
    })
    .await?;
    let project = create!(Project { name: "Garden" }).await?;
    neighbours(project.id, &nas, &proxy).await?;
    let service = &mut machine.service;
    update!(service { compose: on_port(8097) }).await?;
    let backup = stored_backup(&machine.service).await?;
    let refused = async || -> laravel::Result<String> {
        let restore = restores::restore(&backup, Some(&nas), Level::Slight, machine.hub(&app)).await?;
        until(async || Ok(Deployment::find_or_fail(restore.id).await?.finished_at.is_some())).await?;
        let restore = Deployment::find_or_fail(restore.id).await?;
        assert_eq!(restore.status, "failed");
        assert_eq!(Service::find_or_fail(machine.service.id).await?.server_id, None);
        assert!(
            !machine.was_asked("stop ") && !machine.was_asked("rm "),
            "{:?}",
            machine.calls()
        );
        Ok(restore.log.unwrap_or_default())
    };

    for (port, holder) in [
        (8095, "belongs to Blog of nas. Blog of nas is stopped"),
        (8096, "belongs to Notes of nas: its name notes-nas.lan leads there."),
    ] {
        update!(wiki { port }).await?;
        let log = refused().await?;
        assert!(
            log.contains(&format!("Nothing was changed: Port {port} on nas {holder}")),
            "{log}"
        );
        assert!(
            log.contains("The name wiki.lan would lead there: give it another port first."),
            "{log}"
        );
    }

    wiki.delete().await?;
    create!(AgentInstance {
        server: &home,
        service: &machine.service,
        main: true,
    })
    .await?;
    let mut service = Service::find_or_fail(machine.service.id).await?;
    update!(service {
        env: Some("BIND_IP=10.213.7.5\nPORT=8095\nIMAGE=x\nT3_VERSION=1\nHUB_CA=00\n")
    })
    .await?;
    let log = refused().await?;
    assert!(
        log.contains("Nothing was changed: Port 8095 on nas belongs to Blog of nas."),
        "{log}"
    );
    let service = Service::find_or_fail(machine.service.id).await?;
    assert_eq!(service.compose, on_port(8097), "asking writes nothing");
    assert_eq!(service.variables()["BIND_IP"], "10.213.7.5");

    Ok(())
}

/// The end of a restore is told to whatever the owner connected.
#[laravel::test(app = crate::hub)]
async fn a_restore_keeps_a_password_that_stands_for_a_port_to_itself(app: Application) -> laravel::Result<()> {
    let events = event::fake().only::<OperationFinished>();
    destination().await?;
    let mut machine = Machine::new().await?;
    let backup = stored_backup(&machine.service).await?;
    let service = &mut machine.service;
    update!(service {
        compose: COMPOSE.replace("nginx:1.27\n", "nginx:1.27\n    ports: ['${PASSWORD}:80']\n"),
        env: Some("PASSWORD=hunter2-secret\n"),
    })
    .await?;

    let restore = restores::restore(&backup, None, Level::Slight, machine.hub(&app)).await?;
    until(async || Ok(Deployment::find_or_fail(restore.id).await?.finished_at.is_some())).await?;
    until(async || Ok(!events.dispatched::<OperationFinished>().is_empty())).await?;

    let log = Deployment::find_or_fail(restore.id).await?.log.unwrap_or_default();
    let told = &events.dispatched::<OperationFinished>()[0].summary;
    for text in [&log, told] {
        assert!(text.contains("web: entry 1 under `ports` is not a port"), "{text}");
        assert!(!text.contains("hunter2-secret"), "{text}");
    }

    Ok(())
}

/// Somebody saves the file while the restore downloads, and somebody else gets the port while it unpacks.
#[laravel::test(app = crate::hub)]
async fn a_port_taken_while_a_restore_unpacks_brings_the_old_containers_back(app: Application) -> laravel::Result<()> {
    let s3 = SlowServer::new(".tar.gz", |_| EMPTY_ARCHIVE.to_vec()).await?;
    destination_at("garage", &s3.url).await?;
    let taken = async |machine: &Machine| {
        let blog = create!(Service {
            project_id: machine.service.project_id,
            name: "Blog",
            app_name: Service::app_name_for("Blog"),
            compose: "services:\n  web:\n    image: x\n    ports: ['8095:80']\n",
        })
        .await?;
        create!(Deployment {
            service: &blog,
            action: "deploy",
            status: "succeeded",
            compose: Some(blog.compose.clone()),
        })
        .await?;
        Ok::<_, laravel::Error>(blog)
    };
    let refused = "Nothing was changed: Port 8095 on this machine belongs to Blog.";

    let mut machine = Machine::new().await?;
    let backup = stored_backup(&machine.service).await?;
    let restore = restores::restore(&backup, None, Level::Slight, machine.hub(&app)).await?;
    s3.until_asked_for(".tar.gz").await?;
    let service = &mut machine.service;
    update!(service { compose: on_port(8095) }).await?;
    let blog = taken(&machine).await?;
    s3.release();
    until(async || Ok(Deployment::find_or_fail(restore.id).await?.finished_at.is_some())).await?;
    let log = Deployment::find_or_fail(restore.id).await?.log.unwrap_or_default();
    assert!(log.contains(refused), "{log}");
    assert!(!machine.was_asked("stop "), "{log}");
    blog.delete().await?;

    let mut machine = Machine::new().await?;
    let service = &mut machine.service;
    update!(service { compose: on_port(8095) }).await?;
    let backup = stored_backup(&machine.service).await?;
    std::fs::write(machine.dir.join("hold"), "")?;
    let restore = restores::restore(&backup, None, Level::Slight, machine.hub(&app)).await?;
    until(async || {
        Ok(Deployment::find_or_fail(restore.id)
            .await?
            .log
            .is_some_and(|log| log.contains("▸ Unpack")))
    })
    .await?;
    taken(&machine).await?;
    std::fs::remove_file(machine.dir.join("hold"))?;
    until(async || Ok(Deployment::find_or_fail(restore.id).await?.finished_at.is_some())).await?;

    let restore = Deployment::find_or_fail(restore.id).await?;
    let log = restore.log.unwrap_or_default();
    assert_eq!(
        (restore.status.as_str(), restore.changed),
        ("failed", Some(false)),
        "{log}"
    );
    assert!(
        log.contains(refused) && log.contains("What was stopped runs again."),
        "{log}"
    );
    assert!(!machine.was_asked(SWAPS));
    let calls = machine.calls();
    for container in ["db", "web"] {
        let name = machine.container(container);
        assert!(calls.contains(&format!("stop {name}")) && calls.contains(&format!("start {name}")));
        assert!(
            !calls
                .iter()
                .any(|call| call.starts_with("rm ") && call.ends_with(&name)),
            "{calls:?}"
        );
    }
    assert_eq!(Service::find_or_fail(machine.service.id).await?.status, "running");

    Ok(())
}

/// What a push brings may have other volumes than the file the backup was held against.
#[laravel::test(app = crate::hub)]
async fn the_deploy_after_a_restore_runs_the_saved_file(app: Application) -> laravel::Result<()> {
    let git = SlowServer::new("nothing", git_answer).await?;
    let _http = client::fake().with("10.213.7.2:3900/*", client::response().body(EMPTY_ARCHIVE));
    let machine = Machine::new().await?;
    destination().await?;
    deploys_from(&git, &machine.service).await?;
    let backup = stored_backup(&machine.service).await?;

    restores::restore(&backup, None, Level::Slight, machine.hub(&app)).await?;
    let mut follow_up = None;
    until(async || {
        follow_up = Deployment::query()
            .filter(Deployment::action.eq("deploy"))
            .filter(Deployment::finished_at.is_not_null())
            .first()
            .await?;
        Ok(follow_up.is_some())
    })
    .await?;

    let follow_up = follow_up.unwrap();
    assert_eq!(follow_up.compose.as_deref(), Some(COMPOSE));
    assert_eq!(git.asked(), [""; 0]);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_backup_that_does_not_fit_is_restored_only_when_that_was_agreed_to(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("10.213.7.2:3900/*", client::response().body(EMPTY_ARCHIVE));
    let session = unlocked(&app).await?;
    let mut machine = Machine::new().await?;
    destination().await?;
    let backup = stored_backup(&machine.service).await?;
    let service = &mut machine.service;
    update!(service {
        compose: COMPOSE.replace("data:", "other:")
    })
    .await?;
    let page = format!("/services/{}", machine.service.uuid);

    app.get(format!("/backups/{}/comparison", backup.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_json_path("level", "major")
        .assert_json_path("differences.0.level", "major");
    for accepts in [None, Some("none"), Some("slight")] {
        let answer = app
            .post(format!("/backups/{}/restores", backup.uuid))
            .with_cookies_from(&session)
            .from(&page)
            .json(json!({ "server": "local", "accepts": accepts }))
            .await;
        assert_eq!(answer.status(), 422, "{accepts:?}");
        assert!(
            answer.text().contains("which this service doesn't declare"),
            "{}",
            answer.text()
        );
    }
    app.assert_database_count("deployments", 0).await;
    assert!(machine.calls().is_empty(), "{:?}", machine.calls());

    app.post(format!("/backups/{}/restores", backup.uuid))
        .with_cookies_from(&session)
        .from(&page)
        .form([("server", "local"), ("accepts", "major")])
        .await
        .assert_redirect();
    until(async || Ok(machine.was_asked(SWAPS))).await?;

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_whole_server_is_restored_without_what_does_not_fit(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("10.213.7.2:3900/*", client::failed_connection());
    let session = unlocked(&app).await?;
    let nas = create!(Server {
        name: "nas",
        host: "127.0.0.1",
        public_key: "ssh-ed25519 test",
        username: "egor",
    })
    .await?;
    destination().await?;
    for name in ["Wiki", "Shop"] {
        let mut machine = Machine::new().await?;
        stored_backup(&machine.service).await?;
        let service = &mut machine.service;
        update!(service {
            name,
            server_id: Some(nas.id),
            compose: if name == "Shop" {
                COMPOSE.replace("data:", "other:")
            } else {
                COMPOSE.to_owned()
            },
        })
        .await?;
    }

    let page = format!("/servers/{}", nas.uuid);
    app.post(format!("{page}/restores"))
        .with_cookies_from(&session)
        .from(&page)
        .await
        .assert_redirect();
    app.assert_database_count("deployments", 1).await;
    app.get(&page)
        .with_cookies_from(&session)
        .await
        .assert_see("Restoring 1 service(s)")
        .assert_see("The newest backup of Shop doesn't fit");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_database_restore_that_was_given_up_does_not_load_the_dump(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("10.213.7.2:3900/*", client::response().body("select 1;"));
    let machine = Machine::new().await?;
    destination().await?;
    let mut database = managed_database(&machine).await?;
    let backup = stored_dump(&database).await?;
    std::fs::write(machine.dir.join("hold-exec"), "")?;

    assert!(database_backups::restore(&mut database, &backup, machine.hub(&app)).await?);
    until(async || Ok(machine.calls().iter().any(|call| call.starts_with("exec ")))).await?;
    update!(database { status: "failed" }).await?;
    std::fs::remove_file(machine.dir.join("hold-exec"))?;
    laravel::task::sleep(Duration::from_millis(500)).await;

    let calls = machine.calls();
    assert!(
        !calls.iter().any(|call| call.starts_with("exec --interactive ")),
        "{calls:?}"
    );

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_database_backup_given_up_during_the_dump_uploads_nothing(app: Application) -> laravel::Result<()> {
    let http = client::fake();
    let machine = Machine::new().await?;
    destination().await?;
    let database = managed_database(&machine).await?;
    let backup = database_backups::create(&database, "schedule").await?;
    std::fs::write(machine.dir.join("hold-exec"), "")?;

    let running = database_backups::run(backup.id, machine.hub(&app));
    tokio::try_join!(running, async {
        until(async || Ok(machine.calls().iter().any(|call| call.starts_with("exec ")))).await?;
        assert!(database_backups::give_up(DatabaseBackup::find_or_fail(backup.id).await?).await?);
        std::fs::remove_file(machine.dir.join("hold-exec"))?;
        Ok(())
    })?;

    assert!(http.sent().is_empty());
    assert_eq!(DatabaseBackup::find_or_fail(backup.id).await?.status, "failed");

    Ok(())
}

/// What went to the storage under an address ending in `name`.
fn uploaded(http: &client::HttpFake, name: &str) -> Vec<u8> {
    http.sent()
        .iter()
        .find(|request| *request.method() == Method::PUT && request.url().contains(name))
        .unwrap_or_else(|| panic!("{name} was not uploaded"))
        .body()
        .to_vec()
}

#[laravel::test(app = crate::hub)]
async fn a_backup_says_what_it_belongs_to_and_gives_no_secret_away(app: Application) -> laravel::Result<()> {
    let http = client::fake();
    let mut machine = Machine::new().await?;
    destination().await?;
    let account = create!(GitProvider {
        name: "Forgejo",
        kind: "forgejo",
        base_url: "https://git.example.test/",
        account: "egor",
        token: "secret-token",
    })
    .await?;
    let service = &mut machine.service;
    let needs = "      MARIADB_ROOT_PASSWORD: ${DB_PASSWORD}\n";
    update!(service {
        compose: COMPOSE.replace("  web:", &format!("    environment:\n{needs}  web:")),
        env: Some("DB_PASSWORD=hunter2-hunter2\n".to_owned()),
        git_provider_id: Some(account.id),
        repository: Some("egor/wiki".to_owned()),
        branch: Some("main".to_owned()),
        compose_path: Some("compose.yaml".to_owned()),
    })
    .await?;
    databases::adopt_detected(service).await?;
    let service = &machine.service;

    let backup = backups::create(service, "manual").await?;
    backups::run(backup.id, machine.hub(&app)).await?;

    let backup = Backup::find_or_fail(backup.id).await?;
    assert_eq!(backup.status, "succeeded", "{:?}", backup.log);
    let first = http.sent()[0].url().to_owned();
    assert!(first.contains(&backup.manifest_key()), "{first} comes first");
    let manifest = String::from_utf8(uploaded(&http, "/manifest.json")).expect("text");
    let archive = uploaded(&http, "_data.tar.gz").len();
    let dump = uploaded(&http, "/dumps/db.sql").len();
    assert_eq!(backup.size_bytes, (archive + dump) as i64);
    let kept = &backup.identity.as_ref().expect("it is on the row too").0;
    assert_eq!(serde_json::from_str::<Identity>(&manifest)?, *kept);
    for secret in ["hunter2", "secret-token", "MARIADB_ROOT_PASSWORD"] {
        assert!(!manifest.contains(secret), "{secret}");
    }
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&manifest)?,
        json!({
            "format": 1,
            "service": {
                "uuid": service.uuid,
                "name": "Wiki",
                "app_name": service.app_name,
                "project": "Lab",
            },
            "compose": { "sha256": service.compose_version() },
            "git": {
                "url": "https://git.example.test/egor/wiki",
                "branch": "main",
                "path": "compose.yaml",
                "commit": null,
            },
            "volumes": [{
                "name": "data",
                "file": "volumes/data.tar.gz",
                "size": archive,
                "used_by": [{ "service": "db", "target": "/var/lib/mysql" }],
            }],
            "databases": [{
                "service": "db",
                "engine": "mariadb",
                "version": "11",
                "file": "dumps/db.sql",
                "size": dump,
            }],
            "images": {
                "db": "docker.io/library/mariadb:11",
                "web": "docker.io/library/nginx:1.27",
            },
            "variables": ["DB_PASSWORD"],
            "created_at": backup.created_at,
        })
    );

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_backup_covers_what_runs_and_not_an_edit_nobody_deployed(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let mut machine = Machine::new().await?;
    destination().await?;
    // A required variable only the hub knows: the password of the project's database.
    managed_database(&machine).await?;
    let ran = COMPOSE.replace(
        "  web:",
        "    environment:\n      PASSWORD: ${DB_MAIN_PASSWORD:?set by the hub}\n  web:",
    );
    create!(Deployment {
        service: &machine.service,
        action: "deploy",
        status: "succeeded",
        compose: Some(ran.clone()),
        commit: Some("0123abcd".to_owned()),
    })
    .await?;
    // Saved since: another volume and another database, which no container uses yet.
    let edited = COMPOSE.replace("data", "elsewhere").replace(
        "volumes:\n  elsewhere",
        "  cache:\n    image: docker.io/library/postgres:18\nvolumes:\n  elsewhere",
    );
    let service = &mut machine.service;
    update!(service { compose: edited }).await?;
    databases::adopt_detected(service).await?;
    let service = &machine.service;

    let backup = backups::create(service, "manual").await?;
    backups::run(backup.id, machine.hub(&app)).await?;

    let backup = Backup::find_or_fail(backup.id).await?;
    assert_eq!(backup.status, "succeeded", "{:?}", backup.log);
    assert_eq!(backup.volume_names(), [format!("{}_data", service.app_name)]);
    assert_eq!(backup.dump_names(), ["db.sql"]);
    let kept = &backup.identity.as_ref().expect("identity").0;
    assert_eq!(kept.compose.sha256, hex::encode(Sha256::digest(&ran)));

    Ok(())
}
