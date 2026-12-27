//! Containers' icons that are files: read out of a container by a stand-in for Podman, kept by the
//! hub, and shown on Home while it is locked.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use app::config::hub::Hub;
use app::models::{Deployment, GitProvider, Project, Service, User};
use app::support::container_icons;
use app::support::displays::Displays;
use laravel::http::client;
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nthe first picture";
const OTHER_PNG: &[u8] = b"\x89PNG\r\n\x1a\nthe second picture";
const FILE: &str = "container:/data/icon.png";

/// Hands out `icon.tar` beside it for `cp`, and lists what `ps.json` says when a test wrote one.
/// The rest is up to the stand-in every test has.
const PODMAN: &str = r#"#!/bin/sh
here=$(dirname "$0")
echo "$*" >> "$here/calls"
case "$*" in
    "cp shop-ab12cd-web:/data/icon.png -") cat "$here/icon.tar" ;;
    cp\ *) echo "Error: could not be found" >&2; exit 125 ;;
    ps\ *) cat "$here/ps.json" 2>/dev/null || exec "$here/engine" "$@" ;;
    *) exec "$here/engine" "$@" ;;
esac
"#;

fn app() -> Application {
    use std::os::unix::fs::PermissionsExt;
    static APPS: AtomicU32 = AtomicU32::new(0);

    let app = APPS.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rizzy-container-icons-{}-{app}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let podman = dir.join("podman");
    std::fs::write(&podman, PODMAN).unwrap();
    std::fs::set_permissions(&podman, std::fs::Permissions::from_mode(0o755)).unwrap();
    let engine = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/podman");
    std::os::unix::fs::symlink(engine, dir.join("engine")).unwrap();

    app::testing::configure()
        .with_env("HUB_PODMAN", podman.to_string_lossy())
        .with_env("HUB_DATA_DIR", dir.join("data").to_string_lossy())
        .create()
}

fn hub(app: &Application) -> Hub {
    Hub::clone(app.config().section::<Hub>())
}

fn beside_podman(app: &Application, file: &str) -> PathBuf {
    PathBuf::from(hub(app).podman).with_file_name(file)
}

/// What the container has at `/data/icon.png` from now on.
fn put(app: &Application, bytes: &[u8]) {
    let mut header = [0; 512];
    let mut write = |at: usize, text: &str| header[at..at + text.len()].copy_from_slice(text.as_bytes());
    write(0, "icon.png");
    write(100, "0000644");
    write(124, &format!("{:011o}", bytes.len()));
    write(136, "00000000000");
    write(148, "        ");
    write(156, "0");
    write(257, "ustar\x0000");
    let sum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
    header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());

    let mut tar = [&header, bytes].concat();
    tar.resize(tar.len().next_multiple_of(512) + 1024, 0);
    std::fs::write(beside_podman(app, "icon.tar"), tar).unwrap();
}

fn compose(icon: &str) -> String {
    format!("services:\n  web:\n    image: nginx\n    labels:\n      rizzy.icon: '{icon}'\n")
}

async fn shop(icon: &str) -> laravel::Result<Service> {
    let project = create!(Project { name: "Lab" }).await?;

    create!(Service {
        project: &project,
        name: "Shop",
        app_name: "shop-ab12cd",
        compose: compose(icon),
        status: "running",
    })
    .await
}

async fn icon() -> laravel::Result<Option<String>> {
    Ok(Displays::load().await?.named("shop-ab12cd-web").unwrap().icon)
}

async fn signed_in(app: &Application) -> laravel::Result<TestResponse> {
    create!(User {
        name: "Egor",
        email: "egor@example.test",
        password: "correct-horse"
    })
    .await?;

    Ok(app
        .post("/login")
        .form([("email", "egor@example.test"), ("password", "correct-horse")])
        .await)
}

async fn unlocked(app: &Application, login: &TestResponse) -> TestResponse {
    app.post("/unlock")
        .with_cookies_from(login)
        .form([("password", "correct-horse")])
        .await
}

#[laravel::test(app = app)]
async fn the_last_icon_that_could_be_read_stays(app: Application) -> laravel::Result<()> {
    let hub = hub(&app);
    let mut shop = shop(FILE).await?;
    assert_eq!(icon().await?, None);
    let report = container_icons::refresh(&hub, &shop).await?.unwrap();
    assert!(
        report.starts_with("! The icon container:/data/icon.png of web could not be read: "),
        "{report}"
    );

    put(&app, PNG);
    assert_eq!(container_icons::refresh(&hub, &shop).await?, None);
    let first = icon().await?.unwrap();
    assert!(first.starts_with(&format!("/container-icons/{}/web?v=", shop.uuid)));

    put(&app, OTHER_PNG);
    assert_eq!(container_icons::refresh(&hub, &shop).await?, None);
    let second = icon().await?.unwrap();
    assert_ne!(first, second);

    let too_large = [PNG, &vec![0; 256 * 1024]].concat();
    for (refused, reason) in [
        (b"<svg onload=\"alert(1)\"></svg>".as_slice(), "it is no PNG"),
        (&too_large, "is larger than 256 KB"),
    ] {
        put(&app, refused);
        let report = container_icons::refresh(&hub, &shop).await?.unwrap();
        assert!(report.contains(reason), "{report}");
        assert_eq!(icon().await?.as_ref(), Some(&second));
    }

    // So does one that was mistyped, and nobody goes looking for it.
    let calls = || std::fs::read_to_string(beside_podman(&app, "calls")).unwrap();
    let asked = calls();
    for mistyped in ["container:data/icon.png", "repo:/assets/icon.png"] {
        update!(shop {
            compose: compose(mistyped)
        })
        .await?;
        let report = container_icons::refresh(&hub, &shop).await?.unwrap();
        assert!(
            report.starts_with(&format!(
                "! The icon {mistyped} of web could not be read: Write repo:path"
            )),
            "{report}"
        );
        assert_eq!(icon().await?.as_ref(), Some(&second));
    }
    assert_eq!(calls(), asked);

    // Another file that isn't there keeps it too, an icon that is no file takes its place.
    update!(shop {
        compose: compose("container:/gone.png")
    })
    .await?;
    assert!(container_icons::refresh(&hub, &shop).await?.is_some());
    assert_eq!(icon().await?, Some(second));
    update!(shop {
        compose: compose("star")
    })
    .await?;
    container_icons::refresh(&hub, &shop).await?;
    assert_eq!(icon().await?.as_deref(), Some("star"));
    assert_eq!(container_icons::stored(&hub, shop.uuid, "web").await, None);

    Ok(())
}

#[laravel::test(app = app)]
async fn an_icon_comes_from_the_repository_at_the_commit_in_force(app: Application) -> laravel::Result<()> {
    const COMMIT: &str = "1111111111111111111111111111111111111111";
    let hub = hub(&app);
    let mut shop = shop("repo:assets/icon.png").await?;
    // Written by hand, it has no repository around it.
    let report = container_icons::refresh(&hub, &shop).await?.unwrap();
    assert!(report.contains("doesn't deploy from a Git repository"), "{report}");

    let provider = create!(GitProvider {
        name: "Home",
        kind: "forgejo",
        base_url: "https://git.home.test",
        account: "egor",
        token: "fj-token",
    })
    .await?;
    update!(shop {
        git_provider_id: Some(provider.id),
        repository: Some("egor/shop".to_owned()),
        branch: Some("main".to_owned()),
        compose_path: Some("compose.yaml".to_owned()),
        commit: Some(COMMIT.to_owned()),
    })
    .await?;
    let _fake = client::fake()
        .with(
            format!("git.home.test/api/v1/repos/egor/shop/raw/assets/icon.png?ref={COMMIT}").as_str(),
            client::response().body(PNG.to_vec()),
        )
        .with("git.home.test/*", 404)
        .prevent_stray_requests();

    assert_eq!(container_icons::refresh(&hub, &shop).await?, None);
    let shown = icon().await?;
    assert!(shown.as_deref().unwrap().starts_with("/container-icons/"));

    update!(shop {
        compose: compose("repo:gone.png")
    })
    .await?;
    let report = container_icons::refresh(&hub, &shop).await?.unwrap();
    assert!(report.contains("the repository has no gone.png at 1111111"), "{report}");
    assert_eq!(icon().await?, shown);

    Ok(())
}

#[laravel::test(app = app)]
async fn a_save_that_changes_the_label_reads_the_icon(app: Application) -> laravel::Result<()> {
    let login = signed_in(&app).await?;
    let session = unlocked(&app, &login).await;
    let shop = shop("star").await?;
    put(&app, PNG);
    let save = async |compose: String| {
        app.put(format!("/services/{}", shop.uuid))
            .with_cookies_from(&session)
            .form([("compose", compose)])
            .await
            .assert_redirect();
    };

    save(compose(FILE)).await;
    for _ in 0..100 {
        if icon().await?.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(icon().await?.unwrap().starts_with("/container-icons/"));

    // Nothing about the icon changed, so nobody is asked for it.
    let copies = || {
        std::fs::read_to_string(beside_podman(&app, "calls"))
            .unwrap()
            .lines()
            .filter(|call| call.starts_with("cp "))
            .count()
    };
    save(compose(FILE) + "    restart: always\n").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(copies(), 1);

    Ok(())
}

#[laravel::test(app = app)]
async fn variables_are_filled_in_before_a_label_is_shown(app: Application) -> laravel::Result<()> {
    let login = signed_in(&app).await?;
    let session = unlocked(&app, &login).await;
    let shop = shop("star").await?;
    put(&app, PNG);
    let compose = r#"services:
  web:
    image: grafana/grafana:12
    labels: {rizzy.name: "${SITE}", rizzy.icon: "https://${HOST}/a.png"}
  logo:
    image: nginx
    labels: {rizzy.icon: "container:${ICON:-/gone.png}"}
  db:
    image: ${PG_IMAGE}
  old:
    image: nginx
    labels: {rizzy.name: "${UNSET:?set it}"}
"#;
    let save = async |env: &str| {
        app.put(format!("/services/{}", shop.uuid))
            .with_cookies_from(&session)
            .form([("compose", compose), ("env", env)])
            .await
            .assert_redirect();
    };
    let of = async |name: &str| -> laravel::Result<_> { Ok(Displays::load().await?.named(name)) };
    let all = "SITE=Shop\nHOST=icons.lan\nPG_IMAGE=docker.io/library/postgres:18\nUNSET=Set";
    save(all).await;

    let web = of("shop-ab12cd-web").await?.unwrap();
    assert_eq!(web.name.as_deref(), Some("Shop"));
    assert_eq!(web.icon.as_deref(), Some("https://icons.lan/a.png"));
    assert_eq!(web.logo.as_deref(), Some("brand:grafana"));
    let db = of("shop-ab12cd-db").await?.unwrap();
    assert_eq!(db.icon.as_deref(), Some("brand:postgresql"));

    // Only a variable changes, and with it the file the icon is.
    save(&format!("{all}\nICON=/data/icon.png")).await;
    let copied = format!("cp {}-logo:/data/icon.png -", shop.app_name);
    let was_asked = || {
        let calls = std::fs::read_to_string(beside_podman(&app, "calls")).unwrap_or_default();
        calls.lines().any(|call| call == copied)
    };
    for _ in 0..100 {
        if was_asked() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(was_asked());

    // Nobody knows what it says without its variable, so its container is asked.
    let mut shop = Service::find_or_fail(shop.id).await?;
    update!(shop { env: None::<String> }).await?;
    assert_eq!(of("shop-ab12cd-old").await?, None);
    let deployed = [
        ("rizzy.stack", "shop-ab12cd"),
        ("rizzy.service", "old"),
        ("rizzy.name", "Set"),
    ];
    let labels = deployed.map(|(key, value)| (key.to_owned(), value.to_owned())).into();
    let old = Displays::load().await?.of("shop-ab12cd-old", "nginx", &labels);
    assert_eq!(old.name.as_deref(), Some("Set"));

    Ok(())
}

#[laravel::test(app = app)]
async fn a_deploy_reads_the_icon_and_says_when_it_could_not(app: Application) -> laravel::Result<()> {
    let login = signed_in(&app).await?;
    let session = unlocked(&app, &login).await;
    let shop = shop(FILE).await?;
    let deploy = async || -> laravel::Result<String> {
        app.post(format!("/services/{}/deployments", shop.uuid))
            .with_cookies_from(&session)
            .await
            .assert_redirect();
        for _ in 0..100 {
            let last = Deployment::query()
                .order_by(Deployment::id.desc())
                .first()
                .await?
                .unwrap();
            // The follow-up comes after the end, and this is its last step.
            let log = last.log.as_deref().unwrap_or_default().to_owned();
            if last.finished_at.is_some() && (log.contains("The icon") || icon().await?.is_some()) {
                assert_eq!(last.status, "succeeded", "{log}");
                return Ok(log);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the deploy never read the icon");
    };

    assert!(
        deploy()
            .await?
            .contains("! The icon container:/data/icon.png of web could not be read")
    );
    put(&app, PNG);
    assert!(!deploy().await?.contains("The icon"));
    assert!(icon().await?.is_some());

    Ok(())
}

#[laravel::test(app = app)]
async fn a_locked_session_gets_the_stored_icon_and_nothing_else(app: Application) -> laravel::Result<()> {
    let shop = shop(FILE).await?;
    put(&app, PNG);
    container_icons::refresh(&hub(&app), &shop).await?;
    let address = icon().await?.unwrap();
    std::fs::write(
        beside_podman(&app, "ps.json"),
        r#"[{"Id":"1","Names":["shop-ab12cd-web"],"Image":"nginx","State":"running","Labels":{
            "rizzy.stack":"shop-ab12cd","rizzy.service":"web","rizzy.url":"http://shop.lan","rizzy.icon":"container:/data/icon.png"}},
           {"Id":"2","Names":["plex"],"Image":"plex","State":"running","Labels":{
            "rizzy.url":"http://plex.lan","rizzy.icon":"container:/data/icon.png"}}]"#,
    )
    .unwrap();

    app.get(&address).await.assert_redirect_to("/login");
    let session = signed_in(&app).await?;
    let home = app.get("/").with_cookies_from(&session).await.assert_inertia();
    home.equals("services.0.name", "shop-ab12cd-web")
        .equals("services.0.icon", &address)
        // The hub has no business in a container it did not deploy.
        .equals("services.1.name", "plex")
        .equals("services.1.icon", Option::<String>::None);

    let asked = std::fs::read_to_string(beside_podman(&app, "calls"))?;
    let shown = app.get(&address).with_cookies_from(&session).await;
    shown
        .assert_ok()
        .assert_header("content-type", "image/png")
        .assert_header("x-content-type-options", "nosniff")
        .assert_header("content-security-policy", "default-src 'none'");
    assert!(shown.text().ends_with("the first picture"));
    for nothing in [
        format!("/container-icons/{}/db", shop.uuid),
        format!("/container-icons/{}/..%2F..%2Fssh", shop.uuid),
        "/container-icons/0190b0a0-0000-7000-8000-000000000000/web".to_owned(),
        "/container-icons/shop/web".to_owned(),
    ] {
        app.get(&nothing).with_cookies_from(&session).await.assert_not_found();
    }
    assert_eq!(std::fs::read_to_string(beside_podman(&app, "calls"))?, asked);

    // It goes with the service.
    let session = unlocked(&app, &session).await;
    app.delete(format!("/services/{}", shop.uuid))
        .with_cookies_from(&session)
        .form([("forget", "1")])
        .await
        .assert_redirect();
    app.get(&address).with_cookies_from(&session).await.assert_not_found();

    Ok(())
}

/// The engine calls both of these "running" too; only its status line says more.
#[laravel::test(app = app)]
async fn a_container_in_trouble_is_not_shown_as_running(app: Application) -> laravel::Result<()> {
    shop(FILE).await?;
    std::fs::write(
        beside_podman(&app, "ps.json"),
        r#"[{"Id":"1","Names":["shop-ab12cd-web"],"Image":"nginx","State":"running","Status":"Up 2 hours (unhealthy)",
             "Labels":{"rizzy.stack":"shop-ab12cd","rizzy.service":"web","rizzy.url":"http://shop.lan"}},
            {"Id":"2","Names":["shop-ab12cd-job"],"Image":"nginx","State":"running","Status":"Up Less than a second","Restarts":16,
             "Labels":{"rizzy.stack":"shop-ab12cd","rizzy.service":"job","rizzy.url":"http://job.lan"}}]"#,
    )
    .unwrap();
    let session = signed_in(&app).await?;

    app.get("/")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals("services.0.status", "unhealthy")
        .equals("services.1.status", "restarting");

    Ok(())
}
