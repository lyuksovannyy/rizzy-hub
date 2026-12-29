//! A real Authentik, a real outpost of it on "another server" and a real Traefik that asks
//! them. Needs rootless Podman, curl and about 2 GB of memory, so it only runs on request:
//! `cargo test --test outposts_podman -- --ignored --nocapture`. Containers have to reach this
//! machine at `RIZZY_TEST_ADDRESS`, any address of it but the one of its default route; Docker's
//! bridge, 172.17.0.1, is the default. A stand-in for `ssh` runs the other server's Podman
//! commands here and swallows the rest, so no proxy unit is ever installed. Everything it starts
//! has `rizzy-probe-op` in its name and is removed again.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use app::config::hub::Hub;
use app::models::{
    AppInstall, AuthentikSetup, Deployment, InstallRole, Outpost, PendingAdmin, Project, Proxy, Server, Service,
    ServiceDomain, SetupState, User,
};
use app::support::authentik_shell::{script, shell};
use app::support::deploys::{self, Action};
use app::support::{authentik, authentik_setup, guards, proxies};
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const PROBE: &str = "rizzy-probe-op";
const AUTHENTIK: &str = "rizzy-probe-op-ak";
const TRAEFIK: &str = "rizzy-probe-op-traefik";
const HOST: &str = "photos.example.test";
const SECRET_PAGE: &str = "the photos themselves";

/// Podman commands of the hub are single quoted; the proxy's scripts name Traefik's image.
const SSH: &str = r#"#!/bin/sh
for command; do :; done
case "$command" in
    *traefik:v*) cat > /dev/null ;;
    *"'podman' "*) exec sh -c "$command" ;;
    *) cat > /dev/null ;;
esac
"#;

fn podman(args: &[&str]) -> String {
    let output = Command::new("podman").args(args).output().expect("podman runs");
    String::from_utf8_lossy(&output.stdout).into_owned() + &String::from_utf8_lossy(&output.stderr)
}

struct Leftovers(PathBuf);

impl Leftovers {
    fn clean_up() {
        let filter = format!("name={PROBE}");
        for id in podman(&["ps", "-aq", "--filter", &filter]).lines() {
            podman(&["rm", "--force", "--time", "2", id]);
        }
        for volume in podman(&["volume", "ls", "-q", "--filter", &filter]).lines() {
            podman(&["volume", "rm", "--force", volume]);
        }
        for network in podman(&["network", "ls", "-q", "--filter", &filter]).lines() {
            podman(&["network", "rm", "--force", network]);
        }
    }
}

impl Drop for Leftovers {
    fn drop(&mut self) {
        if std::env::var_os("RIZZY_TEST_KEEP").is_none() {
            Self::clean_up();
        }
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// What a visitor who isn't signed in gets: the status, where they are sent and the page.
struct Visit {
    status: u16,
    location: String,
    body: String,
}

struct Site {
    address: String,
    config: PathBuf,
    proxy: Proxy,
    server: Server,
}

impl Site {
    fn visit(&self) -> Visit {
        let output = Command::new("curl")
            .args(["-sk", "--max-time", "20", "-w", "\n%{http_code} %{redirect_url}"])
            .args(["--connect-to", &format!("{HOST}:443:{}:19443", self.address)])
            .arg(format!("https://{HOST}/"))
            .output()
            .expect("curl runs");
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        let (body, last) = text.rsplit_once('\n').expect("a status line");
        let (status, location) = last.split_once(' ').expect("a status");

        Visit {
            status: status.parse().expect("a number"),
            location: location.to_owned(),
            body: body.to_owned(),
        }
    }

    /// Gives Traefik the routes the hub tells this proxy now, and answers with them.
    async fn serve(&self) -> laravel::Result<String> {
        let config = proxies::config(&self.proxy, &self.server).await?.unwrap();
        let routes = config.dynamic_config();
        std::fs::write(self.config.join("routes.yml"), &routes)?;
        tokio::time::sleep(Duration::from_secs(3)).await;

        Ok(routes)
    }
}

async fn until<T>(what: &str, mut look: impl AsyncFnMut() -> laravel::Result<Option<T>>) -> laravel::Result<T> {
    for _ in 0..240 {
        if let Some(found) = look().await? {
            return Ok(found);
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    for deployment in Deployment::query().get().await? {
        println!("--- {}\n{}", deployment.status, deployment.log.unwrap_or_default());
    }
    panic!("never happened: {what}");
}

/// The app behind the sign-in. Answers whoever asks.
async fn photos() -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut request = [0; 4096];
            let _ = stream.read(&mut request).await;
            let answer = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{SECRET_PAGE}",
                SECRET_PAGE.len()
            );
            let _ = stream.write_all(answer.as_bytes()).await;
        }
    });

    port
}

#[laravel::test(app = app::testing::with_real_podman)]
#[ignore]
async fn a_real_outpost_guards_what_its_server_serves(app: Application) -> laravel::Result<()> {
    Leftovers::clean_up();
    let dir = std::env::temp_dir().join(format!("rizzy-outposts-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("dynamic"))?;
    let _leftovers = Leftovers(dir.clone());
    std::fs::write(dir.join("ssh"), SSH)?;
    std::fs::set_permissions(dir.join("ssh"), PermissionsExt::from_mode(0o755))?;
    let path = std::env::var("PATH").unwrap_or_default();
    // SAFETY: the only test of this file, before it starts anything.
    unsafe { std::env::set_var("PATH", format!("{}:{path}", dir.display())) };

    let hub = app.config().section::<Hub>().clone();
    let address = std::env::var("RIZZY_TEST_ADDRESS").unwrap_or_else(|_| "172.17.0.1".into());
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
    let session = app
        .post("/unlock")
        .with_cookies_from(&login)
        .form([("password", "correct-horse")])
        .await;

    // Authentik on the hub's own machine...
    create!(Server {
        name: "hub",
        host: "127.0.0.1",
        port: 22,
        username: "podman",
        public_key: "",
        status: "ready",
        local: true,
        wg_address: Some(address.clone()),
    })
    .await?;
    let project = create!(Project { name: "Installed apps" }).await?;
    let authentik = create!(Service {
        project: &project,
        name: "Authentik",
        app_name: AUTHENTIK,
        compose: include_str!("../resources/catalog/authentik.yml")
            .replace("docker.io/library/", "mirror.gcr.io/library/"),
        env: Some(format!(
            "BIND_IP={address}\nPORT=19024\nROOT_URL=http://{address}:19024/\nDB_PASSWORD=probe\n\
             SECRET_KEY=probe-0123456789-0123456789-0123456789-0123456789\nADMIN_PASSWORD=probe-bootstrap\n"
        )),
    })
    .await?;
    create!(AppInstall {
        service: &authentik,
        app_key: "authentik",
        role: InstallRole::Core,
        singleton_key: Some("authentik"),
    })
    .await?;
    let admin = PendingAdmin {
        user_id: None,
        username: "egor".into(),
        name: "Egor".into(),
        email: "egor@example.test".into(),
        password: "correct-horse-battery".into(),
    };
    authentik_setup::begin(&authentik, admin).await?;
    let deployment = create!(Deployment {
        service: &authentik,
        action: "deploy",
        status: "queued",
    })
    .await?;
    deploys::running(deployment.id, Action::Deploy, hub.clone()).await?;
    let setup = AuthentikSetup::of(&authentik).await?;
    assert_eq!(setup.state, SetupState::Ready, "{:?}", setup.failure);

    // ...and a server with a proxy, whose domain it guards from afar at first.
    let server = create!(Server {
        name: "rizzy-probe-op",
        host: "probe.example.test",
        port: 22,
        username: "podman",
        public_key: "",
        status: "ready",
        wg_address: Some("127.0.0.2"),
    })
    .await?;
    let proxy = create!(Proxy { server: &server }).await?;
    let mut domain = create!(ServiceDomain {
        proxy: &proxy,
        hostname: HOST,
        protocol: "http",
        scope: "lan",
        port: i64::from(photos().await),
        public_port: 443,
        target_host: Some("127.0.0.1"),
        guarded: true,
        authentik_id: Some(authentik.id),
    })
    .await?;
    let site = Site {
        address: address.clone(),
        config: dir.join("dynamic"),
        proxy,
        server,
    };
    podman(&[
        "run",
        "--detach",
        "--name",
        TRAEFIK,
        "--network",
        "host",
        "--volume",
        &format!("{}:/dynamic", site.config.display()),
        &app_image(),
        &format!("--entrypoints.websecure.address={address}:19443"),
        "--providers.file.directory=/dynamic",
        "--providers.file.watch=true",
    ]);
    let ready = authentik_setup::ready(&authentik).await?.expect("ready");
    authentik::sync_guard(&hub, &domain, &ready).await.unwrap();
    guards::serve(&hub, &domain, &ready).await?.unwrap();
    let routes = site.serve().await?;
    assert!(
        routes.contains(&format!("http://{address}:19024/outpost.goauthentik.io/")),
        "{routes}"
    );
    let visit = site.visit();
    assert_eq!(
        visit.status, 302,
        "the first request already: {} {}",
        visit.body, visit.location
    );

    // The outpost beside it takes over.
    app.post(format!("/sso/{}/outposts", authentik.uuid))
        .with_cookies_from(&session)
        .from("/sso")
        .form([("servers[]", site.server.uuid.to_string())])
        .await
        .assert_redirect_to("/sso");
    let outpost = Outpost::query().first_or_fail().await?;
    let service = Service::find_or_fail(outpost.service_id).await?;
    until("the outpost guards the domain", async || {
        domain.refresh().await?;
        Ok((domain.guarded_by_id == Some(service.id)).then_some(()))
    })
    .await?;
    let container = format!("{}-outpost", service.app_name);
    let routes = site.serve().await?;
    assert!(
        routes.contains("http://127.0.0.2:9000/outpost.goauthentik.io/"),
        "{routes}"
    );
    let visit = site.visit();
    println!("{} -> {}", visit.status, visit.location);
    assert_eq!(visit.status, 302, "{}", visit.body);
    assert!(
        visit
            .location
            .starts_with(&format!("http://{address}:19024/application/o/authorize/")),
        "people are sent to Authentik's own address, not to {}",
        visit.location
    );
    assert!(!visit.body.contains(SECRET_PAGE));

    // Stopped, nobody gets in: not before the hub notices, and with 503 once it did.
    podman(&["stop", "--time", "2", &container]);
    let visit = site.visit();
    println!("just stopped: {}", visit.status);
    assert!(
        visit.status >= 500 && !visit.body.contains(SECRET_PAGE),
        "{}",
        visit.status
    );
    guards::reopen(&hub).await?;
    let routes = site.serve().await?;
    assert!(!routes.contains("outpost.goauthentik.io"), "{routes}");
    assert_eq!(site.visit().status, 503);

    podman(&["start", &container]);
    until("the outpost answers again", async || {
        guards::reopen(&hub).await?;
        let routes = site.serve().await?;
        Ok((routes.contains("127.0.0.2:9000") && site.visit().status == 302).then_some(()))
    })
    .await?;

    // Removed, Authentik itself guards the domain again and has forgotten the outpost.
    app.delete(format!("/outposts/{}", outpost.uuid))
        .with_cookies_from(&session)
        .from("/sso")
        .await
        .assert_redirect_to("/sso");
    until("the outpost is gone", async || {
        Ok(Service::find(service.id).await?.is_none().then_some(()))
    })
    .await?;
    assert!(!podman(&["ps", "-a", "--format", "{{.Names}}"]).contains(&container));
    site.serve().await?;
    let visit = site.visit();
    assert_eq!(visit.status, 302, "{}", visit.body);
    until("Authentik forgets the outpost", async || {
        let script = script(
            "from authentik.outposts.models import Outpost\nif Outpost.objects.filter(uuid=ARGS['uuid']).exists():\n    refuse('still there')",
            &json!({ "uuid": outpost.uuid.to_string() }),
        );
        let gone = shell().await.unwrap().run(&hub, &authentik, &script).await;
        Ok(gone.is_ok().then_some(()))
    })
    .await?;

    Ok(())
}

fn app_image() -> String {
    hub_ops::proxy::IMAGE.replace("docker.io/library/", "mirror.gcr.io/library/")
}
