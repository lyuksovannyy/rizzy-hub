//! The nightly cleanup on this machine's real Podman, with images from Docker Hub:
//! `cargo test --test cleanups_real -- --ignored --nocapture`.
//! The engine gets a storage of its own, so nothing else on the machine is seen or touched.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use app::config::hub::Hub;
use app::models::{Deployment, Maintenance, Project, Service};
use app::support::cleanups;
use app::support::deploys::{self, Action};
use laravel::model::{create, update};
use laravel::testing::prelude::*;

const GOOD: &str = "docker.io/library/alpine:3.17.8";
const BROKEN: &str = "docker.io/library/alpine:3.17.9";
/// On the machine before any deploy, as an image of its owner's.
const OWN: &str = "docker.io/library/busybox:1.36.0";

fn folder() -> PathBuf {
    std::env::temp_dir().join(format!("rizzy-real-cleanup-{}", std::process::id()))
}

fn hub() -> Application {
    use std::os::unix::fs::PermissionsExt;

    let dir = folder();
    std::fs::create_dir_all(&dir).unwrap();
    let podman = dir.join("podman");
    let script = format!(
        "#!/bin/sh\nexec /usr/bin/podman --root '{0}/root' --runroot '{0}/run' \"$@\"\n",
        dir.display()
    );
    std::fs::write(&podman, script).unwrap();
    std::fs::set_permissions(&podman, PermissionsExt::from_mode(0o755)).unwrap();

    app::testing::configure()
        .with_env("HUB_PODMAN", podman.to_string_lossy())
        .with_env("HUB_DEPLOY_WATCH_SECONDS", "2")
        .create()
}

fn run(podman: &Path, args: &[&str]) -> String {
    let output = Command::new(podman).args(args).output().unwrap();
    assert!(output.status.success(), "{args:?}: {output:?}");

    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn has(podman: &Path, image: &str) -> bool {
    let output = Command::new(podman).args(["image", "exists", image]).status();

    output.unwrap().success()
}

async fn deploy(hub: &Hub, service: &Service, image: &str, command: &str) -> laravel::Result<Deployment> {
    let mut service = Service::find_or_fail(service.id).await?;
    update!(service {
        compose: format!(
            "services:\n  web:\n    image: {image}\n    command: [sh, -c, '{command}']\n    volumes: ['data:/data']\n\
             volumes: {{data: {{}}}}\n"
        )
    })
    .await?;
    let id = deploys::start(&service, Action::Deploy, hub.clone()).await?.id;
    for _ in 0..600 {
        if !Deployment::find_or_fail(id).await?.is_active() {
            break;
        }
        laravel::task::sleep(Duration::from_millis(200)).await;
    }
    let deployment = Deployment::find_or_fail(id).await?;
    println!("{}\n", deployment.log.as_deref().unwrap_or_default());

    Ok(deployment)
}

async fn scenario(hub: Hub, service: Service) -> laravel::Result<()> {
    let podman = Path::new(&hub.podman);
    run(podman, &["pull", "--quiet", OWN]);
    assert_eq!(
        deploy(&hub, &service, GOOD, "echo kept > /data/note; sleep 900")
            .await?
            .status,
        "succeeded"
    );
    assert_eq!(deploy(&hub, &service, BROKEN, "exit 3").await?.status, "failed");
    assert_eq!(deploy(&hub, &service, OWN, "exit 3").await?.status, "failed");
    assert!(has(podman, BROKEN), "the failed deploy left it, with its tag");

    assert!(cleanups::run(&hub).await?);

    let report = Maintenance::current().await?.cleanup_report.unwrap().0;
    println!("{report:#}");
    assert!(!has(podman, BROKEN));
    assert!(has(podman, GOOD) && has(podman, OWN));
    assert_eq!(report["machines"][0]["images"], 1);
    let web = format!("{}-web", service.app_name);
    assert_eq!(run(podman, &["exec", &web, "cat", "/data/note"]), "kept");

    // A version beyond those to keep goes the same way.
    let mut settings = Maintenance::current().await?;
    update!(settings { kept_versions: 1 }).await?;
    assert_eq!(deploy(&hub, &service, BROKEN, "sleep 900").await?.status, "succeeded");
    assert!(!has(podman, GOOD), "the deploy took it off already");
    assert!(cleanups::run(&hub).await?);
    assert!(has(podman, BROKEN), "it runs now");
    assert_eq!(run(podman, &["exec", &web, "cat", "/data/note"]), "kept");

    Ok(())
}

#[laravel::test(app = crate::hub)]
#[ignore = "needs a real Podman and Docker Hub"]
async fn images_of_failed_deploys_go_and_nothing_else(app: Application) -> laravel::Result<()> {
    let hub = app.config().section::<Hub>().clone();
    let project = create!(Project { name: "Lab" }).await?;
    let service = create!(Service {
        project: &project,
        name: "Probe",
        compose: "",
        app_name: format!("rizzy-probe-cleanup-{}", hub_ops::hex(3)),
    })
    .await?;
    let podman = PathBuf::from(&hub.podman);

    let outcome = laravel::task::spawn(scenario(hub, service)).await;

    // Whatever happened, nothing of it stays. The storage is this test's own.
    for id in run(&podman, &["ps", "--all", "--quiet"]).lines() {
        run(&podman, &["rm", "--force", "--volumes", "--time", "0", id]);
    }
    let _ = Command::new("podman")
        .args(["unshare", "rm", "-rf"])
        .arg(folder())
        .status();

    outcome?
}
