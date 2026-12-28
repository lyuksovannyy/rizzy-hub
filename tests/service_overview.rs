//! What a service's Overview is sent: its containers as the engine describes them, its databases
//! and volumes under the names of the Compose file, and how the last operation went.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use app::config::hub::Hub;
use app::models::{Database, Deployment, Project, Server, Service, User};
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

/// Lists the containers of `shop-ab12cd` and describes them with `inspect.json`.
const PODMAN: &str = r#"#!/bin/sh
here=$(dirname "$0")
echo "$*" >> "$here/calls"
case "$*" in
    "ps --all --quiet --no-trunc --filter label=rizzy.stack=shop-ab12cd") echo 1; echo 2 ;;
    "inspect --type container "*) cat "$here/inspect.json" ;;
esac
"#;

const COMPOSE: &str = "services:
  web:
    image: ghcr.io/me/shop:1.4
    labels:
      rizzy.name: Storefront
      rizzy.icon: cart
    volumes: [uploads:/srv/uploads]
  worker:
    image: ghcr.io/me/shop:1.4
    volumes: [uploads:/var/uploads]
  db:
    image: postgres:18.1
    volumes: [data:/var/lib/postgresql]
volumes:
  uploads:
  data:
";

fn app() -> Application {
    use std::os::unix::fs::PermissionsExt;
    static APPS: AtomicU32 = AtomicU32::new(0);

    let app = APPS.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rizzy-service-overview-{}-{app}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let podman = dir.join("podman");
    std::fs::write(&podman, PODMAN).unwrap();
    std::fs::set_permissions(&podman, std::fs::Permissions::from_mode(0o755)).unwrap();

    app::testing::configure()
        .with_env("HUB_PODMAN", podman.to_string_lossy())
        .create()
}

fn beside_podman(app: &Application, file: &str) -> PathBuf {
    Path::new(&app.config().section::<Hub>().podman).with_file_name(file)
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

async fn shop(server_id: Option<u64>) -> laravel::Result<Service> {
    let project = create!(Project { name: "Lab" }).await?;

    create!(Service {
        project: &project,
        server_id,
        name: "Shop",
        app_name: "shop-ab12cd",
        compose: COMPOSE,
        status: "running",
    })
    .await
}

/// As `inspect` writes a container of the shop, with `more` between the braces.
fn container(name: &str, service: &str, state: &str, more: &str) -> String {
    format!(
        r#"{{"Id":"{name}","Name":"{name}","State":{state},"Config":{{"Image":"ghcr.io/me/shop:1.4","Env":["TOKEN=hunter2"],
            "Labels":{{"rizzy.stack":"shop-ab12cd","rizzy.service":"{service}","note":"hunter3"}}}}{more}}}"#
    )
}

#[laravel::test(app = app)]
async fn containers_come_after_the_page_with_their_condition_and_volumes(app: Application) -> laravel::Result<()> {
    let shop = shop(None).await?;
    let unnamed = "ab".repeat(32);
    let mounts = format!(
        r#","Mounts":[{{"Type":"volume","Name":"shop-ab12cd_uploads","Destination":"/srv/uploads","RW":true}},
            {{"Type":"volume","Name":"{unnamed}","Destination":"/cache","RW":true}},
            {{"Type":"bind","Source":"/etc/ssl","Destination":"/ssl","RW":false}}]"#
    );
    let sick = r#"{"Status":"running","StartedAt":"2026-12-20T10:00:00Z","Health":{"Status":"unhealthy","Log":[{"Output":"connection refused\n"}]}}"#;
    let up = r#"{"Status":"running","StartedAt":"2026-12-20T10:00:00Z"}"#;
    std::fs::write(
        beside_podman(&app, "inspect.json"),
        format!(
            "[{},{},{},{}]",
            container("shop-ab12cd-web", "web", sick, &mounts),
            container(
                "shop-ab12cd-worker",
                "worker",
                r#"{"Status":"exited","ExitCode":3}"#,
                ""
            ),
            // A deploy is still finding out about these.
            container("next.shop-ab12cd-web", "web", up, ""),
            container("try.shop-ab12cd-worker", "worker", up, ""),
        ),
    )
    .unwrap();
    let session = unlocked(&app).await?;

    let page = app
        .get(format!("/services/{}", shop.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia();
    page.missing("containers").deferred("default", &["containers"]);
    assert!(!beside_podman(&app, "calls").exists());

    let loaded = page.load_deferred_props().await;
    loaded
        .has_count("containers.list", 2)
        .equals("containers.error", Option::<String>::None)
        .equals("containers.list.0.name", "shop-ab12cd-web")
        .equals("containers.list.0.service", "web")
        .equals("containers.list.0.display.name", "Storefront")
        .equals("containers.list.0.display.icon", "cart")
        .equals("containers.list.0.status", "unhealthy")
        .equals("containers.list.0.reason", "connection refused")
        .equals("containers.list.0.has_check", true)
        .has_count("containers.list.0.volumes", 2)
        .equals("containers.list.0.volumes.0.name", "shop-ab12cd_uploads")
        .equals("containers.list.0.volumes.0.unnamed", false)
        .equals("containers.list.0.volumes.1.unnamed", true)
        .equals("containers.list.1.status", "failed")
        .equals("containers.list.1.status_detail", "exit code 3")
        // Labels and variables can hold secrets.
        .missing("containers.list.0.labels")
        .missing("containers.list.0.env");

    Ok(())
}

/// While a deploy is held or was cut off, the new container can be all that runs of its service.
#[laravel::test(app = app)]
async fn a_new_container_that_alone_serves_is_shown_under_its_own_name(app: Application) -> laravel::Result<()> {
    let shop = shop(None).await?;
    let session = unlocked(&app).await?;
    let up = r#"{"Status":"running","StartedAt":"2026-12-20T10:00:00Z"}"#;
    let stopped = r#"{"Status":"exited","ExitCode":0}"#;
    let created = r#"{"Status":"created"}"#;
    let next = container("next.shop-ab12cd-web", "web", up, "");
    let old = container("shop-ab12cd-web", "web", stopped, "");
    let waiting = container("next.shop-ab12cd-worker", "worker", created, "");
    let tried = container("try.shop-ab12cd-db", "db", up, "");

    for (found, shown) in [
        (vec![&next, &waiting, &tried], vec!["next.shop-ab12cd-web"]),
        (vec![&old, &next], vec!["shop-ab12cd-web", "next.shop-ab12cd-web"]),
    ] {
        let found: Vec<&str> = found.into_iter().map(String::as_str).collect();
        std::fs::write(beside_podman(&app, "inspect.json"), format!("[{}]", found.join(","))).unwrap();

        let loaded = app
            .get(format!("/services/{}", shop.uuid))
            .with_cookies_from(&session)
            .await
            .assert_inertia()
            .load_deferred_props()
            .await;
        loaded.has_count("containers.list", shown.len());
        for (index, name) in shown.into_iter().enumerate() {
            loaded
                .equals(&format!("containers.list.{index}.name"), name)
                .equals(&format!("containers.list.{index}.service"), "web");
        }
    }

    Ok(())
}

#[laravel::test(app = app)]
async fn a_machine_that_does_not_answer_holds_nothing_up(app: Application) -> laravel::Result<()> {
    let nas = create!(Server {
        name: "nas",
        host: "nas.invalid",
        username: "podman",
        public_key: "ssh-ed25519 AAAA",
        status: "ready",
    })
    .await?;
    let shop = shop(Some(nas.id)).await?;
    let session = unlocked(&app).await?;

    app.get(format!("/services/{}", shop.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia()
        .missing("containers")
        .has_count("stack.volumes", 3)
        .load_deferred_props()
        .await
        .has_count("containers.list", 0)
        .has("containers.error");

    Ok(())
}

#[laravel::test(app = app)]
async fn databases_and_volumes_go_by_the_names_of_the_file(app: Application) -> laravel::Result<()> {
    let shop = shop(None).await?;
    let session = unlocked(&app).await?;
    let path = format!("/services/{}", shop.uuid);

    app.get(&path)
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals("stack.displays.web.name", "Storefront")
        .equals("stack.displays.worker.name", Option::<String>::None)
        .has_count("detected", 1)
        .equals("detected.0.service", "db")
        .equals("detected.0.brand", "postgresql")
        .equals("detected.0.display.icon", "brand:postgresql")
        .equals("detected.0.backup", "raw")
        .equals("detected.0.database", Option::<String>::None);

    // "Manage it" is the only way back after "Stop managing".
    let manage = || {
        app.post(format!("{path}/databases"))
            .with_cookies_from(&session)
            .from(&path)
            .form([("name", "db")])
    };
    manage().await.assert_redirect();
    let database = Database::query().first().await?.expect("managed");
    app.delete(format!("/databases/{}", database.uuid))
        .with_cookies_from(&session)
        .await
        .assert_redirect();
    assert!(!Database::query().exists().await?);
    manage().await.assert_redirect();
    let database = Database::query().first().await?.expect("managed again");

    app.get(&path)
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals("detected.0.backup", "dumped")
        .equals("detected.0.database", database.uuid.to_string());

    Ok(())
}

#[laravel::test(app = app)]
async fn a_database_is_copied_only_with_a_volume_the_backup_takes(app: Application) -> laravel::Result<()> {
    let shop = shop(None).await?;
    let session = unlocked(&app).await?;
    let compose = "services:
  cache:
    image: valkey/valkey:9.0.1
  host:
    image: redis:8.4.0
    volumes: [/srv/redis:/data]
  shared:
    image: redis:8.4.0
    volumes: [media:/data]
  kept:
    image: redis:8.4.0
    volumes: [data:/data]
volumes:
  data:
  media:
    external: true
";
    update!(Service::query().filter(Service::id.eq(shop.id)) { compose: compose }).await?;

    let page = app
        .get(format!("/services/{}", shop.uuid))
        .with_cookies_from(&session)
        .await
        .assert_inertia();
    page.has_count("detected", 4);
    for (index, (service, backup)) in [
        ("cache", "none"),
        ("host", "none"),
        ("shared", "none"),
        ("kept", "volume"),
    ]
    .into_iter()
    .enumerate()
    {
        page.equals(&format!("detected.{index}.service"), service)
            .equals(&format!("detected.{index}.backup"), backup);
    }

    Ok(())
}

#[laravel::test(app = app)]
async fn the_last_deployment_says_why_it_failed_and_keeps_its_log(app: Application) -> laravel::Result<()> {
    let shop = shop(None).await?;
    let session = unlocked(&app).await?;
    let path = format!("/services/{}", shop.uuid);
    create!(Deployment {
        service: &shop,
        action: "deploy",
        status: "failed",
        compose: COMPOSE,
        log: "▸ Pull images\n\n✗ web did not turn healthy\n",
    })
    .await?;

    app.get(&path)
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals("latest_deployment.status", "failed")
        .equals("latest_deployment.reason", "web did not turn healthy")
        .equals("latest_deployment.images", ["shop:1.4", "postgres:18.1"])
        .missing("latest_deployment.log");

    create!(Deployment {
        service: &shop,
        action: "deploy",
        status: "succeeded",
        commit: "0123456789abcdef",
        compose: COMPOSE,
        log: "▸ Start web\n",
    })
    .await?;

    app.get(&path)
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals("latest_deployment.reason", Option::<String>::None)
        .equals("latest_deployment.commit", "0123456789abcdef")
        .has_count("latest_deployment.images", 0);

    Ok(())
}
