//! Installs a real Forgejo and signs in as the admin the hub made. Needs rootless Podman, curl
//! and a few minutes, so it only runs on request:
//! `cargo test --test forgejo_podman -- --ignored --nocapture`. Everything it starts is called
//! `rizzy-probe-w3-apps-git…`, listens on loopback only and is removed again.

use std::process::Command;

use app::config::hub::Hub;
use app::models::{Deployment, Project, Service, User};
use app::support::deploys::{self, Action};
use app::support::forgejo;
use laravel::model::create;
use laravel::testing::prelude::*;

const NAME: &str = "rizzy-probe-w3-apps-git";
const URL: &str = "http://127.0.0.1:19025";

fn run(program: &str, args: &[&str]) -> String {
    let output = Command::new(program).args(args).output().expect("it runs");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

struct Leftovers;

impl Drop for Leftovers {
    fn drop(&mut self) {
        let filter = format!("name=^{NAME}");
        for id in run("podman", &["ps", "-aq", "--filter", &filter]).lines() {
            run("podman", &["rm", "--force", "--time", "2", id]);
        }
        for kind in ["volume", "network"] {
            for name in run("podman", &[kind, "ls", "-q", "--filter", &filter]).lines() {
                run("podman", &[kind, "rm", "--force", name]);
            }
        }
    }
}

async fn deploy(hub: &Hub, service: &Service) -> laravel::Result<String> {
    let mut deployment = create!(Deployment {
        service: service,
        action: "deploy",
        status: "queued",
    })
    .await?;
    deploys::running(deployment.id, Action::Deploy, hub.clone()).await?;
    deployment.refresh().await?;
    let log = deployment.log.unwrap_or_default();
    assert_eq!(deployment.status, "succeeded", "{log}");

    Ok(log)
}

#[laravel::test(app = app::testing::with_real_podman)]
#[ignore]
async fn a_real_forgejo_has_the_hubs_admin_and_takes_no_strangers(app: Application) -> laravel::Result<()> {
    let _leftovers = Leftovers;
    let hub = app.config().section::<Hub>().clone();
    let user = create!(User {
        name: "Egor",
        email: "egor@example.test",
        password: "correct-horse"
    })
    .await?;
    let extra: String = forgejo::first_variables(&user)
        .iter()
        .map(|(key, value)| format!("{key}={value}\n"))
        .collect();
    let project = create!(Project { name: "Probe" }).await?;
    let mut service = create!(Service {
        project: &project,
        name: NAME,
        app_name: NAME,
        // From a registry that doesn't limit pulls.
        compose: include_str!("../resources/catalog/forgejo.yml")
            .replace("docker.io/library/", "mirror.gcr.io/library/"),
        env: Some(format!(
            "BIND_IP=127.0.0.1\nPORT=19025\nSSH_PORT=19026\nROOT_URL={URL}/\nDB_PASSWORD=probe\n\
             SECRET_KEY=probe-secret\n{extra}"
        )),
    })
    .await?;

    let log = deploy(&hub, &service).await?;
    assert!(log.contains("✓ Forgejo admin: egor can sign in"), "{log}");
    service.refresh().await?;
    let password = service.variables()["ADMIN_PASSWORD"].clone();
    assert!(!log.contains(&password), "the deploy log shows the password");

    let me = run(
        "curl",
        &["-s", "-u", &format!("egor:{password}"), &format!("{URL}/api/v1/user")],
    );
    let me: serde_json::Value = serde_json::from_str(&me).expect("Forgejo answers");
    assert_eq!(me["login"], "egor", "{me}");
    assert_eq!(me["is_admin"], true, "{me}");
    let sign_up = run("curl", &["-s", &format!("{URL}/user/sign_up")]);
    assert!(
        !sign_up.contains("name=\"retype\""),
        "the registration form is open to anyone"
    );

    // Another deploy leaves the admin alone.
    let log = deploy(&hub, &service).await?;
    assert!(!log.contains("Forgejo admin"), "{log}");
    service.refresh().await?;
    assert_eq!(service.variables()["ADMIN_PASSWORD"], password);

    Ok(())
}
