//! Containers, images and volumes against stand-ins for `podman`, `docker` and `ssh`, which
//! answer with what real engines printed (see `crates/hub-ops/tests/captures`). The hub's own
//! Podman is the one `HUB_PODMAN` names; `ssh` and `docker` are found through the `PATH` of this
//! file's own process.

use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::Duration;

use app::config::hub::Hub;
use app::models::{Backup, Database, DatabaseBackup, Deployment, Project, Server, Service, User};
use app::support::{backups, deploys};
use laravel::cache;
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const STACK: &str = "rizzy-probe-w9-containers";
/// The untagged image of the 5.4 capture, and one of its containers' images.
const UNTAGGED: &str = "d002dadb5ece93e05ca3fa7a7e011190257954ac2958e425af9646b85fc9fc04";
const USED: &str = "846446f1570e732233d3026bfa80b922f2b2dee4a2bc9f0bf57825171ef9bd49";
const ANONYMOUS: &str = "bf663ad41ded1c63e9c080db70b658f1323bfcf7dfedf7c5fc004ad3480882fc";

/// Answers like Podman 5 or 6. A container's log is three lines, and `endless` never ends. A shell
/// in a container writes down its process and prints for ever.
const PODMAN: &str = r#"#!/bin/sh
here=$(dirname "$0")
echo "$*" >> "$here/podman-calls"
case "$*" in
    *label=rizzy.helper=*) echo '[]' ;;
    ps\ *) echo 1; echo 2; echo 3 ;;
    "inspect --type container rizzy-"*|"inspect --type container 0"*)
        for last; do :; done
        name=$last; [ "$last" = 0123456789ab ] && name=rizzy-mariadb
        echo "[{\"Id\":\"id-of-$name\",\"Name\":\"$name\",\"State\":{\"Status\":\"running\"}}]" ;;
    "inspect --type container stack-"*)
        echo "[{\"Id\":\"id-of-$4\",\"Name\":\"$4\",\"State\":{\"Status\":\"exited\"},\"Config\":{\"Labels\":{\"rizzy.stack\":\"rizzy-probe-w9-containers\"}}}]" ;;
    "inspect --type container main-db-"*)
        echo "[{\"Id\":\"id-of-$4\",\"Name\":\"$4\",\"State\":{\"Status\":\"running\"},\"Config\":{\"Labels\":{\"rizzy.database\":\"$4\"}}}]" ;;
    "inspect --type container old-proxy")
        echo "[{\"Id\":\"id-of-$4\",\"Name\":\"$4\",\"State\":{\"Status\":\"running\"},\"Config\":{\"Labels\":{\"PODMAN_SYSTEMD_UNIT\":\"rizzy-proxy.service\"}}}]" ;;
    "exec --interactive "*)
        for name; do [ "$name" = sh ] && break; container=$name; done
        echo $$ > "$here/shell-in-$container"; exec yes ;;
    "start id-of-stack-slow") while [ -e "$here/slow-start" ]; do sleep 0.02; done ;;
    "inspect --type container gone") echo "Error: no such container gone" >&2; exit 125 ;;
    "inspect --type container "*) cat "$here/podman-containers.json" ;;
    "images "*) echo 1; echo 1; echo 2 ;;
    "image inspect "*) cat "$here/podman-images.json" ;;
    "volume ls "*) echo 1 ;;
    "volume inspect "*) cat "$here/podman-volumes.json" ;;
    "system df "*) cat "$here/podman-df.txt" ;;
    "logs "*" endless") echo "first line"; exec sleep 60 ;;
    "logs "*" gone") echo "Error: no container with name or ID \"gone\" found" >&2; exit 125 ;;
    "logs "*) echo one; echo two >&2; printf three ;;
esac
"#;

/// Two unused images. Deleting the first takes until the test says it is done.
const SLOW_PODMAN: &str = r#"#!/bin/sh
here=$(dirname "$0")
echo "$*" >> "$here/slow-podman-calls"
case "$*" in
    "images "*) echo aaaa; echo bbbb ;;
    "image inspect "*) echo '[{"Id":"aaaa"},{"Id":"bbbb"}]' ;;
    "rmi aaaa") while [ ! -e "$here/first-image-gone" ]; do sleep 0.05; done ;;
esac
"#;

/// One volume that belongs to nobody the hub knows, and the container on it.
const SHARING_PODMAN: &str = r#"#!/bin/sh
case "$*" in
    ps\ *|"volume ls "*) echo shared ;;
    "inspect --type container "*)
        echo '[{"Id":"1","Name":"notes-web","State":{"Status":"running"},"Config":{"Labels":{"rizzy.name":"Web"}},
            "Mounts":[{"Type":"volume","Name":"shared","Destination":"/data","RW":true}]}]' ;;
    "volume inspect "*) echo '[{"Name":"shared","Driver":"local"}]' ;;
esac
"#;

const DOCKER: &str = r#"#!/bin/sh
here=$(dirname "$0")
echo "$*" >> "$here/docker-calls"
case "$*" in
    *prune*) exit 1 ;;
    ps\ *) echo 1 ;;
    "inspect --type container "*) cat "$here/docker-containers.json" ;;
    "images "*dangling=true) echo untagged ;;
    "images "*) echo tagged ;;
    "image inspect "*) cat "$here/docker-images.json" ;;
    "volume ls "*) echo 1 ;;
    "volume inspect "*) cat "$here/docker-volumes.json" ;;
    "system df "*) cat "$here/docker-volume-sizes.json" ;;
esac
"#;

/// Runs the remote command here, except on `down.example.test`.
const SSH: &str = r#"#!/bin/sh
for last; do :; done
case "$*" in
    *@down.example.test*) echo "Warning: Permanently added it to the list of known hosts." >&2; echo "ssh: connect to host down.example.test port 22: Connection timed out" >&2; exit 255 ;;
esac
exec sh -c "$last"
"#;

static BIN: LazyLock<PathBuf> = LazyLock::new(|| {
    use std::os::unix::fs::PermissionsExt;

    let dir = std::env::temp_dir().join(format!("rizzy-fake-engines-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, script) in [
        ("podman", PODMAN),
        ("slow-podman", SLOW_PODMAN),
        ("sharing-podman", SHARING_PODMAN),
        ("docker", DOCKER),
        ("ssh", SSH),
    ] {
        std::fs::write(dir.join(name), script).unwrap();
        std::fs::set_permissions(dir.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let captures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("crates/hub-ops/tests/captures");
    for (capture, name) in [
        ("podman-5.4-containers.json", "podman-containers.json"),
        ("podman-5.4-images.json", "podman-images.json"),
        ("podman-6.2-volumes.json", "podman-volumes.json"),
        ("podman-6.2-df.txt", "podman-df.txt"),
        ("docker-29-containers.json", "docker-containers.json"),
        ("docker-29-images.json", "docker-images.json"),
        ("docker-29-volumes.json", "docker-volumes.json"),
        ("docker-29-volume-sizes.json", "docker-volume-sizes.json"),
    ] {
        std::fs::copy(captures.join(capture), dir.join(name)).unwrap();
    }
    let path = std::env::var("PATH").unwrap_or_default();
    // SAFETY: nothing in this process reads the environment through C while tests start...
    unsafe { std::env::set_var("PATH", format!("{}:{path}", dir.display())) };
    dir
});

fn app() -> Application {
    app_with("podman")
}

fn slow_app() -> Application {
    app_with("slow-podman")
}

fn sharing_app() -> Application {
    app_with("sharing-podman")
}

fn app_with(podman: &str) -> Application {
    app::testing::configure()
        .with_env("HUB_PODMAN", BIN.join(podman).to_string_lossy())
        .create()
}

/// Whether the engine was asked for exactly this. Tests share the list, so they use names of
/// their own.
fn asked(engine: &str, command: &str) -> bool {
    std::fs::read_to_string(BIN.join(format!("{engine}-calls")))
        .unwrap_or_default()
        .lines()
        .any(|line| line == command)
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

async fn server(name: &str, host: &str, runtime: &str) -> laravel::Result<Server> {
    create!(Server {
        name,
        host,
        username: "deploy",
        public_key: "ssh-ed25519 AAAA",
        status: "ready",
        runtime,
    })
    .await
}

/// The service the captured containers carry the label of.
async fn service() -> laravel::Result<Service> {
    let project = create!(Project { name: "Lab" }).await?;

    create!(Service {
        project: &project,
        name: "Probe",
        app_name: STACK,
        compose: "services:\n  web:\n    image: alpine\n",
        status: "running",
    })
    .await
}

fn key(server: &Server) -> String {
    format!("on_{}", server.uuid)
}

#[laravel::test(app = app)]
async fn every_machine_answers_for_itself(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let service = service().await?;
    let docker = server("nas", "nas.example.test", "docker").await?;
    let down = server("attic", "down.example.test", "podman").await?;

    let page = app
        .get("/containers")
        .with_cookies_from(&session)
        .await
        .assert_inertia();
    page.component("Containers/Index")
        .has_count("machines", 3)
        .equals("machines.0.id", "local")
        .missing("on_local")
        .deferred(&docker.uuid.to_string(), &[&key(&docker)]);

    let page = page.load_deferred_props().await;
    for (key, runtime) in [("on_local".to_owned(), "podman"), (key(&docker), "docker")] {
        page.has_count(&format!("{key}.rows"), if runtime == "podman" { 2 } else { 3 })
            .equals(&format!("{key}.error"), Option::<String>::None);
    }
    page.equals("on_local.rows.0.name", format!("{STACK}-web"))
        .equals("on_local.rows.0.status", "running")
        .equals("on_local.rows.0.owner.href", format!("/services/{}", service.uuid))
        .equals("on_local.rows.1.status", "failed")
        .equals("on_local.rows.1.status_detail", "exit code 3")
        .equals("on_local.rows.1.owner.kind", "compose")
        .has_count(&format!("{}.rows", key(&down)), 0)
        .satisfies(&format!("{}.error", key(&down)), |error: String| {
            error.starts_with("ssh: connect") && error.ends_with("Connection timed out")
        });
    assert!(!serde_json::to_string(&page.page().props)?.contains("hunter2"));

    Ok(())
}

#[laravel::test(app = app)]
async fn a_container_goes_by_the_name_its_service_gives_it(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let mut service = service().await?;
    // Saved, not deployed: the container itself carries neither label.
    update!(service {
        compose: "services:\n  web:\n    image: alpine\n    labels: {rizzy.name: Probe web, rizzy.icon: star, secret: s3cret}\n",
        color: Some("teal".to_owned()),
    })
    .await?;

    for (path, container) in [
        ("/containers", "on_local.rows.0"),
        ("/images", "on_local.rows.1.used_by.0"),
        ("/volumes", "on_local.rows.0.used_by.0"),
    ] {
        let page = app
            .get(path)
            .with_cookies_from(&session)
            .await
            .assert_inertia()
            .load_deferred_props()
            .await;
        page.equals(&format!("{container}.display.name"), "Probe web")
            .equals(&format!("{container}.display.icon"), "star");
        let sent = serde_json::to_string(&page.page().props)?;
        for label in ["rizzy.stack", "rizzy.name", "a,b=c", "s3cret"] {
            assert!(!sent.contains(label), "{label} reached {path}");
        }
        if path != "/volumes" {
            assert!(sent.contains(r#""color":"teal""#), "{path}");
        }
    }

    // The engine isn't asked about a container the hub deployed.
    for (path, component) in [("logs", "Containers/Logs"), ("terminal", "Containers/Terminal")] {
        app.get(format!("/containers/local/{STACK}-web/{path}"))
            .with_cookies_from(&session)
            .await
            .assert_inertia()
            .component(component)
            .equals("name", format!("{STACK}-web"))
            .equals("display.name", "Probe web")
            .equals("owner.kind", "service");
        let page = app
            .get(format!("/containers/local/gone/{path}"))
            .with_cookies_from(&session)
            .await
            .assert_inertia();
        page.equals("owner", Option::<String>::None);
        page.missing("display").deferred("default", &["display"]);
        page.load_deferred_props()
            .await
            .equals("display", Option::<String>::None);
    }

    Ok(())
}

#[laravel::test(app = app)]
async fn the_hubs_own_machine_is_listed_once(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    app.post("/servers/local")
        .with_cookies_from(&session)
        .form([("username", "egor")])
        .await;
    server("nas", "nas.example.test", "docker").await?;
    let hub = Server::this_machine().await?.expect("the hub's machine has a row");

    app.get("/containers")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .has_count("machines", 2)
        .equals("machines.0.id", "local")
        .equals("machines.0.name", hub.name)
        .equals("machines.1.runtime", "Docker");

    Ok(())
}

#[laravel::test(app = app)]
async fn an_old_link_to_one_machine_becomes_a_filter(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let nas = server("nas", "nas.example.test", "docker").await?;

    app.get(format!("/containers?server={}", nas.uuid))
        .with_cookies_from(&session)
        .await
        .assert_redirect_to(format!("/containers?containers.f.server={}", nas.uuid));
    app.get("/containers?server=0190b0a0-0000-7000-8000-000000000000")
        .with_cookies_from(&session)
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test(app = app)]
async fn the_hubs_own_containers_refuse_to_stop_or_go(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let act = async |name: &str, action: &str| {
        app.post(format!("/containers/local/{name}/actions"))
            .with_cookies_from(&session)
            .from("/containers")
            .form([("action", action)])
            .await
            .assert_redirect_to("/containers");
    };

    for name in [
        "rizzy-hub",
        "rizzy-hub-scheduler",
        "rizzy-mariadb",
        "rizzy-proxy",
        "rizzy-dns",
        "rizzy-s3-main",
        // The start of its ID, instead of its name.
        "0123456789ab",
        // Renamed, but still the proxy's unit.
        "old-proxy",
    ] {
        act(name, "stop").await;
        act(name, "remove").await;
        let id = if name.starts_with('0') { "rizzy-mariadb" } else { name };
        assert!(!asked("podman", &format!("stop id-of-{id}")), "{name}");
        assert!(!asked("podman", &format!("rm --force id-of-{id}")), "{name}");
    }
    act("rizzy-hub", "restart").await;
    assert!(!asked("podman", "restart id-of-rizzy-hub"));
    // systemd would restart the hub along with it.
    act("rizzy-mariadb", "restart").await;
    assert!(!asked("podman", "restart id-of-rizzy-mariadb"));

    act("rizzy-proxy", "restart").await;
    assert!(asked("podman", "restart id-of-rizzy-proxy"));
    act("rizzy-blog-x1-web", "stop").await;
    assert!(asked("podman", "stop id-of-rizzy-blog-x1-web"));
    act("rizzy-blog-x1-web", "remove").await;
    assert!(asked("podman", "rm --force id-of-rizzy-blog-x1-web"));

    // On another machine it is not the database this hub needs.
    let vps = server("vps", "vps.example.test", "podman").await?;
    app.post(format!("/containers/{}/rizzy-mariadb/actions", vps.uuid))
        .with_cookies_from(&session)
        .form([("action", "restart")])
        .await;
    assert!(asked("podman", "restart id-of-rizzy-mariadb"));

    Ok(())
}

#[laravel::test(app = app)]
async fn containers_are_left_alone_while_the_hub_works_on_them(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let act = async |name: &str, action: &str| {
        app.post(format!("/containers/local/{name}/actions"))
            .with_cookies_from(&session)
            .from("/containers")
            .form([("action", action)])
            .await
            .assert_redirect_to("/containers");
    };
    let service = service().await?;
    let backup = create!(Backup {
        service: &service,
        trigger: "manual",
        status: "running",
        prefix: "probe",
        runner: app::support::operations::runner(),
        heartbeat_at: laravel::now().timestamp(),
    })
    .await?;

    for action in ["start", "stop", "restart", "remove"] {
        act("stack-web", action).await;
    }
    for command in ["start", "stop", "restart", "rm --force"] {
        assert!(!asked("podman", &format!("{command} id-of-stack-web")), "{command}");
    }
    app.get("/containers")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .load_deferred_props()
        .await
        .equals(
            "on_local.rows.0.busy",
            "A backup of this service is running. Try again when it's done.",
        )
        .equals("on_local.rows.1.busy", Option::<String>::None);

    backup.delete().await?;
    act("stack-web", "start").await;
    assert!(asked("podman", "start id-of-stack-web"));

    let database = create!(Database {
        project_id: service.project_id,
        name: "main",
        engine: "mariadb",
        container: "main-db-x1",
        status: "running",
    })
    .await?;
    let dump = create!(DatabaseBackup {
        database_id: database.id,
        trigger: "manual",
        status: "running",
        key: "probe",
        runner: app::support::operations::runner(),
        heartbeat_at: laravel::now().timestamp(),
    })
    .await?;
    act("main-db-x1", "stop").await;
    assert!(!asked("podman", "stop id-of-main-db-x1"));
    dump.delete().await?;
    act("main-db-x1", "stop").await;
    assert!(asked("podman", "stop id-of-main-db-x1"));

    Ok(())
}

/// Two containers on the same data would be the end of it.
#[laravel::test(app = app)]
async fn nothing_begins_while_somebody_starts_a_container_by_hand(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let service = service().await?;
    let hub = app.config().section::<Hub>().clone();
    std::fs::write(BIN.join("slow-start"), "")?;
    let starting = async {
        app.post("/containers/local/stack-slow/actions")
            .with_cookies_from(&session)
            .from("/containers")
            .form([("action", "start")])
            .await
            .assert_redirect_to("/containers");
        Ok::<_, laravel::Error>(())
    };
    let meanwhile = async {
        while !asked("podman", "start id-of-stack-slow") {
            laravel::task::sleep(Duration::from_millis(20)).await;
        }
        // Another container of the service needn't wait, and is through before the first.
        app.post("/containers/local/stack-other/actions")
            .with_cookies_from(&session)
            .from("/containers")
            .form([("action", "restart")])
            .await
            .assert_redirect_to("/containers");
        let stop = deploys::start_if_free(&service, deploys::Action::Stop, hub.clone()).await?;
        let backup = backups::claim(&service, "manual").await?;
        assert!(cache::has(&in_hand(&service)).await?, "the scheduler can see it");
        std::fs::remove_file(BIN.join("slow-start"))?;
        assert!(asked("podman", "restart id-of-stack-other"));
        assert!(stop.is_none());
        assert!(backup.is_none(), "it would copy what the container writes");
        Ok::<_, laravel::Error>(())
    };
    let (started, looked) = tokio::join!(starting, meanwhile);
    started?;
    looked?;

    assert!(!cache::has(&in_hand(&service)).await?);
    let backup = backups::claim(&service, "manual").await?.expect("it is through");
    backup.delete().await?;
    let stop = deploys::start_if_free(&service, deploys::Action::Stop, hub).await?;
    assert!(stop.is_some());

    Ok(())
}

fn in_hand(service: &Service) -> String {
    format!("services:{}:in-hand", service.id)
}

/// Nightly updates and backups begin in the scheduler, another process than the one that starts it.
#[laravel::test(app = app)]
async fn nothing_begins_while_another_process_starts_a_container(app: Application) -> laravel::Result<()> {
    let service = service().await?;
    let hub = app.config().section::<Hub>().clone();
    cache::put(&in_hand(&service), "web-server", 2.minutes()).await?;

    let stop = deploys::start_if_free(&service, deploys::Action::Stop, hub.clone()).await?;
    let backup = backups::claim(&service, "manual").await?;
    let pushed = deploys::start_or_wait(&service, hub.clone()).await?;

    assert!(stop.is_none() && backup.is_none());
    assert_eq!(pushed.status, "waiting");
    assert_eq!(
        Deployment::query().count().await?,
        1,
        "nothing is left of what was refused"
    );
    assert_eq!(Backup::query().count().await?, 0);
    pushed.delete().await?;

    // The one that started it died.
    app.travel(3.minutes());
    assert!(
        deploys::start_if_free(&service, deploys::Action::Stop, hub)
            .await?
            .is_some()
    );

    Ok(())
}

#[laravel::test(app = app)]
async fn an_image_goes_only_when_it_was_named_and_nothing_uses_it(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let nas = server("nas", "nas.example.test", "docker").await?;

    let page = app
        .get("/images")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .load_deferred_props()
        .await;
    page.component("Containers/Images")
        .has_count("on_local.rows", 2)
        .equals("on_local.rows.0.id", UNTAGGED)
        .equals("on_local.rows.0.kept", Option::<String>::None)
        .has_count("on_local.rows.1.used_by", 2)
        .has(&format!("{}.rows.0.kept", key(&nas)));
    assert!(asked("docker", "images --quiet --no-trunc --filter dangling=true"));

    let clean = async |images: serde_json::Value| {
        app.post("/images/local/cleanups")
            .with_cookies_from(&session)
            .from("/images")
            .json(json!({ "images": images }))
            .await
    };
    clean(json!([USED, "f".repeat(64)])).await;
    assert!(!asked("podman", &format!("rmi {USED}")));
    assert!(!asked("podman", &format!("rmi {}", "f".repeat(64))));
    clean(json!(["--all"])).await.assert_unprocessable();

    // A deploy may be about to start a container from it...
    let service = service().await?;
    let deployment = create!(Deployment {
        service: &service,
        action: "deploy",
        status: "running",
        runner: app::support::operations::runner(),
        heartbeat_at: laravel::now().timestamp(),
    })
    .await?;
    clean(json!([UNTAGGED])).await;
    assert!(!asked("podman", &format!("rmi {UNTAGGED}")));

    deployment.delete().await?;
    clean(json!([UNTAGGED])).await;
    assert!(asked("podman", &format!("rmi {UNTAGGED}")));
    let calls = std::fs::read_to_string(BIN.join("podman-calls"))?;
    assert!(!calls.contains("prune") && !calls.contains("rmi --force"));

    Ok(())
}

#[laravel::test(app = slow_app)]
async fn a_cleanup_stops_when_a_deploy_starts(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let service = service().await?;

    let clean = async {
        app.post("/images/local/cleanups")
            .with_cookies_from(&session)
            .from("/images")
            .json(json!({ "images": ["aaaa", "bbbb"] }))
            .await
    };
    let deploy = async {
        while !asked("slow-podman", "rmi aaaa") {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let deployment = create!(Deployment {
            service: &service,
            action: "deploy",
            status: "running",
            runner: app::support::operations::runner(),
            heartbeat_at: laravel::now().timestamp(),
        })
        .await;
        std::fs::write(BIN.join("first-image-gone"), "").unwrap();
        deployment
    };
    let (_, deployment) = tokio::time::timeout(Duration::from_secs(20), async { tokio::join!(clean, deploy) })
        .await
        .expect("the cleanup ends");
    deployment?;

    assert!(!asked("slow-podman", "rmi bbbb"));

    Ok(())
}

#[laravel::test(app = app)]
async fn a_volume_goes_alone_and_only_once_its_name_is_typed(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let data = format!("{STACK}-data");

    let page = app
        .get("/volumes")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .load_deferred_props()
        .await;
    page.component("Containers/Volumes")
        .equals("on_local.rows.0.name", &data)
        .equals("on_local.rows.0.used_by.0.container", format!("{STACK}-web"))
        .equals("on_local.rows.0.owner.kind", "removed")
        .equals("on_local.rows.1.size", 190_400)
        .equals("on_local.rows.1.anonymous", true)
        .equals("on_local.rows.1.kept", Option::<String>::None);

    let delete = async |volume: &str, typed: &str| {
        app.delete(format!("/volumes/local/{volume}"))
            .with_cookies_from(&session)
            .from("/volumes")
            .form([("name", typed)])
            .await
    };
    delete(ANONYMOUS, "bf66").await.assert_invalid(&["name"]);
    assert!(!asked("podman", &format!("volume rm {ANONYMOUS}")));

    delete(&data, &data).await.assert_redirect_to("/volumes");
    assert!(!asked("podman", &format!("volume rm {data}")));

    delete(ANONYMOUS, ANONYMOUS).await.assert_redirect_to("/volumes");
    assert!(asked("podman", &format!("volume rm {ANONYMOUS}")));

    Ok(())
}

#[laravel::test(app = sharing_app)]
async fn a_volume_in_use_says_which_container_it_means(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;

    app.get("/volumes")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .load_deferred_props()
        .await
        .equals("on_local.rows.0.used_by.0.display.name", "Web")
        .equals("on_local.rows.0.kept", "Used by Web (notes-web).");

    Ok(())
}

#[laravel::test(app = app)]
async fn a_log_is_sent_line_by_line_until_it_ends(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;

    app.get("/containers/local/blog/logs?since=600")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .component("Containers/Logs")
        .equals("tail", 2000)
        .equals("since", 600);

    let log = app
        .get("/containers/local/blog/logs/stream?since=600")
        .with_cookies_from(&session)
        .await;
    log.assert_ok();
    let text = log.text();
    for line in ["one", "two", "three"] {
        assert!(text.contains(&format!("\"{line}\"")), "{text}");
    }
    assert!(text.contains("event: closed\ndata: \"ended\""), "{text}");
    assert!(asked(
        "podman",
        "logs --follow --timestamps --tail 2000 --since 600s blog"
    ));

    let gone = app
        .get("/containers/local/gone/logs/stream")
        .with_cookies_from(&session)
        .await;
    assert!(gone.text().contains("no container with name"), "{}", gone.text());
    assert!(
        gone.text().contains("event: closed\ndata: \"failed\""),
        "{}",
        gone.text()
    );

    Ok(())
}

#[laravel::test(app = app)]
async fn an_open_log_ends_when_the_hub_locks(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;

    let lock = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        app.delete("/unlock").with_cookies_from(&session).await;
    };
    let follow = async {
        app.get("/containers/local/endless/logs/stream")
            .with_cookies_from(&session)
            .await
    };
    let (log, ()) = tokio::time::timeout(Duration::from_secs(20), async { tokio::join!(follow, lock) })
        .await
        .expect("the log ends with the unlock");

    assert!(log.text().contains("first line"), "{}", log.text());
    assert!(log.text().contains("event: closed\ndata: \"locked\""), "{}", log.text());

    Ok(())
}

#[laravel::test(app = app)]
async fn a_shell_has_a_page_that_names_its_container(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;

    app.get("/containers/local/blog/terminal")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .component("Containers/Terminal")
        .equals("machine.id", "local")
        .equals("name", "blog");

    Ok(())
}

/// Asks for the shell of `container` over a real connection, as a browser on `origin` would.
async fn open_shell(
    app: &Application,
    session: &TestResponse,
    container: &str,
    origin: Option<&str>,
) -> laravel::Result<(TcpStream, String)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let host = listener.local_addr()?.to_string();
    let router = app.clone().into_router();
    tokio::spawn(async move { axum::serve(listener, router).await });

    let cookies: Vec<&str> = session
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|cookie| cookie.to_str().ok()?.split(';').next())
        .collect();
    let origin = origin.map_or_else(|| format!("http://{host}"), str::to_owned);
    let mut socket = TcpStream::connect(&host).await?;
    socket
        .write_all(
            format!(
                "GET /containers/local/{container}/terminal/socket HTTP/1.1\r\nHost: {host}\r\nOrigin: {origin}\r\n\
                 Cookie: {}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\n\
                 Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
                cookies.join("; ")
            )
            .as_bytes(),
        )
        .await?;
    let mut answer = vec![0; 12];
    socket.read_exact(&mut answer).await?;

    Ok((socket, String::from_utf8_lossy(&answer).into_owned()))
}

/// The process of the shell in `container`, once it printed all that the way to a browser that
/// doesn't read can hold.
async fn stuck_shell(container: &str) -> String {
    let mut printed = String::new();
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let Ok(pid) = std::fs::read_to_string(BIN.join(format!("shell-in-{container}"))) else {
            continue;
        };
        let io = std::fs::read_to_string(format!("/proc/{}/io", pid.trim())).unwrap_or_default();
        let wrote = io.lines().find(|line| line.starts_with("wchar")).unwrap_or_default();
        if !wrote.is_empty() && wrote == printed {
            return pid.trim().to_owned();
        }
        printed = wrote.to_owned();
    }
}

fn runs(pid: &str) -> bool {
    std::path::Path::new("/proc").join(pid).exists()
}

#[laravel::test(app = app)]
async fn a_shell_ends_when_the_hub_locks_even_if_its_browser_stopped_reading(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;

    let (socket, answer) = open_shell(&app, &session, "stuck", None).await?;
    assert_eq!(answer, "HTTP/1.1 101");
    let pid = tokio::time::timeout(Duration::from_secs(60), stuck_shell("stuck"))
        .await
        .expect("the shell fills the connection");

    app.delete("/unlock").with_cookies_from(&session).await;
    tokio::time::timeout(Duration::from_secs(20), async {
        // What was started in the container is hung up last.
        while runs(&pid) || !hung_up("stuck") {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the shell ends with the unlock");
    drop(socket);

    Ok(())
}

fn hung_up(container: &str) -> bool {
    std::fs::read_to_string(BIN.join("podman-calls"))
        .unwrap_or_default()
        .lines()
        .any(|line| line.starts_with(&format!("exec {container} sh -c ")) && line.contains("kill -HUP"))
}

#[laravel::test(app = app)]
async fn a_shell_says_why_it_ended_and_opens_for_the_hubs_own_pages_only(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;

    let (_, answer) = open_shell(&app, &session, "foreign", Some("https://evil.example")).await?;
    assert_eq!(answer, "HTTP/1.1 403");
    assert!(!BIN.join("shell-in-foreign").exists());

    let (mut socket, answer) = open_shell(&app, &session, "read", None).await?;
    assert_eq!(answer, "HTTP/1.1 101");
    let read = async {
        let mut printed = Vec::new();
        socket.read_to_end(&mut printed).await.map(|_| printed)
    };
    let lock = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        app.delete("/unlock").with_cookies_from(&session).await;
    };
    let (printed, ()) = tokio::time::timeout(Duration::from_secs(20), async { tokio::join!(read, lock) })
        .await
        .expect("the connection closes with the unlock");
    let printed = printed?;
    let end = String::from_utf8_lossy(&printed[printed.len().saturating_sub(200)..]).into_owned();
    assert!(end.contains("Locked. Unlock again to reconnect."), "{end}");

    let (_, answer) = open_shell(&app, &session, "locked", None).await?;
    assert_eq!(answer, "HTTP/1.1 403");

    Ok(())
}
