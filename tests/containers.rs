//! Containers, images and volumes against stand-ins for `podman`, `docker` and `ssh`, which
//! answer with what real engines printed (see `crates/hub-ops/tests/captures`). The hub's own
//! Podman is the one `HUB_PODMAN` names; `ssh` and `docker` are found through the `PATH` of this
//! file's own process.

use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::Duration;

use app::models::{Deployment, Project, Server, Service, User};
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

const STACK: &str = "rizzy-probe-w9-containers";
/// The untagged image of the 5.4 capture, and one of its containers' images.
const UNTAGGED: &str = "d002dadb5ece93e05ca3fa7a7e011190257954ac2958e425af9646b85fc9fc04";
const USED: &str = "846446f1570e732233d3026bfa80b922f2b2dee4a2bc9f0bf57825171ef9bd49";
const ANONYMOUS: &str = "bf663ad41ded1c63e9c080db70b658f1323bfcf7dfedf7c5fc004ad3480882fc";

/// Answers like Podman 5 or 6. A container's log is three lines, and `endless` never ends.
const PODMAN: &str = r#"#!/bin/sh
here=$(dirname "$0")
echo "$*" >> "$here/podman-calls"
case "$*" in
    ps\ *) echo 1; echo 2; echo 3 ;;
    "inspect --type container rizzy-"*|"inspect --type container 0"*)
        for last; do :; done
        name=$last; [ "$last" = 0123456789ab ] && name=rizzy-mariadb
        echo "[{\"Id\":\"id-of-$name\",\"Name\":\"$name\",\"State\":{\"Status\":\"running\"}}]" ;;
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
    for (name, script) in [("podman", PODMAN), ("docker", DOCKER), ("ssh", SSH)] {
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
    let podman = BIN.join("podman");

    app::testing::configure()
        .with_env("HUB_PODMAN", podman.to_string_lossy())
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
    ] {
        act(name, "stop").await;
        act(name, "remove").await;
        let id = if name.starts_with('0') { "rizzy-mariadb" } else { name };
        assert!(!asked("podman", &format!("stop id-of-{id}")), "{name}");
        assert!(!asked("podman", &format!("rm --force id-of-{id}")), "{name}");
    }
    act("rizzy-hub", "restart").await;
    assert!(!asked("podman", "restart id-of-rizzy-hub"));

    act("rizzy-proxy", "restart").await;
    assert!(asked("podman", "restart id-of-rizzy-proxy"));
    act("rizzy-blog-x1-web", "stop").await;
    assert!(asked("podman", "stop id-of-rizzy-blog-x1-web"));
    act("rizzy-blog-x1-web", "remove").await;
    assert!(asked("podman", "rm --force id-of-rizzy-blog-x1-web"));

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
        .equals("on_local.rows.0.used_by.0", format!("{STACK}-web"))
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

#[laravel::test(app = app)]
async fn a_log_is_sent_line_by_line_until_it_ends(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;

    app.get("/containers/local/blog/logs?tail=100&since=600")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .component("Containers/Logs")
        .equals("tail", 100)
        .equals("since", 600);

    let log = app
        .get("/containers/local/blog/logs/stream?tail=100&since=600")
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
        "logs --follow --timestamps --tail 100 --since 600s blog"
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
