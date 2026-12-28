//! Automatic updates on this machine's real Podman and Docker, against Docker Hub:
//! `cargo test --test image_updates_real -- --ignored --nocapture --test-threads 1`.
//! Docker is reached as a remote server is, with a stand-in for `ssh` that runs the command here.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

use app::config::hub::Hub;
use app::models::{Deployment, ImageUpdate, Maintenance, Project, Server, Service};
use app::support::deploys::{self, Action};
use app::support::image_updates;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::ToSpan;

/// The tag the services name, and an older version that a machine has under it.
const TAG: &str = "docker.io/library/alpine:3.17.9";
const OLDER: &str = "docker.io/library/alpine:3.17.8";

const PODMAN: &str = r#"#!/bin/sh
PATH='PATH_OF_BEFORE'
[ "$1" = pull ] && [ -e "$(dirname "$0")/offline" ] && exit 0
exec podman "$@"
"#;

const SSH: &str = r#"#!/bin/sh
for command; do :; done
case "$command" in
    *"'docker' 'pull'"*) [ -e "$(dirname "$0")/offline" ] && exit 0 ;;
    *"'docker' "*) ;;
    *) echo "not here: $command" >&2; exit 1 ;;
esac
exec sh -c "$command"
"#;

/// `podman` and `ssh` as the hub finds them. While `offline` is there, a pull does nothing: that
/// is how a machine comes to have an old image under a tag.
static BIN: LazyLock<PathBuf> = LazyLock::new(|| {
    use std::os::unix::fs::PermissionsExt;

    let dir = std::env::temp_dir().join(format!("rizzy-real-updates-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = std::env::var("PATH").unwrap_or_default();
    for (name, script) in [("podman", PODMAN), ("ssh", SSH)] {
        let script = script.replace("PATH_OF_BEFORE", &path);
        std::fs::write(dir.join(name), script).unwrap();
        std::fs::set_permissions(dir.join(name), PermissionsExt::from_mode(0o755)).unwrap();
    }
    // SAFETY: every test of this file comes through this before it does anything else.
    unsafe { std::env::set_var("PATH", format!("{}:{path}", dir.display())) };
    dir
});

fn hub() -> Application {
    let podman = BIN.join("podman");
    app::testing::configure()
        .with_env("HUB_PODMAN", podman.to_string_lossy())
        .with_env("HUB_DEPLOY_WATCH_SECONDS", "3")
        .create()
}

/// One engine of this machine and a service on it.
struct Real {
    app: Application,
    program: &'static str,
    service: Service,
}

impl Real {
    fn hub(&self) -> Hub {
        self.app.config().section::<Hub>().clone()
    }

    fn run(&self, args: &[&str]) -> String {
        let output = Command::new(self.program).args(args).output().unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");

        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn offline(&self, offline: bool) {
        let marker = BIN.join("offline");
        match offline {
            true => std::fs::write(marker, "").unwrap(),
            false => drop(std::fs::remove_file(marker)),
        }
    }

    async fn deploy(&self, command: &str) -> laravel::Result<Deployment> {
        let mut service = Service::find_or_fail(self.service.id).await?;
        update!(service {
            compose: format!(
                "services:\n  web:\n    image: {TAG}\n    command: [sh, -c, {command:?}]\n    labels: \
                 {{rizzy.update: 'true'}}\n  beside:\n    image: {OLDER}\n    command: [sleep, '900']\n"
            )
        })
        .await?;
        let deployment = deploys::start(&service, Action::Deploy, self.hub()).await?;

        self.ended(deployment.id).await
    }

    async fn ended(&self, id: u64) -> laravel::Result<Deployment> {
        for _ in 0..900 {
            if !Deployment::find_or_fail(id).await?.is_active() {
                break;
            }
            laravel::task::sleep(Duration::from_millis(200)).await;
        }
        let deployment = Deployment::find_or_fail(id).await?;
        println!("{}\n", deployment.log.as_deref().unwrap_or_default());

        Ok(deployment)
    }

    /// Runs tonight's job and answers with what it deployed.
    async fn night(&self) -> laravel::Result<Option<Deployment>> {
        let last = async || Deployment::query().order_by(Deployment::id.desc()).first().await;
        let before = last().await?.map(|last| last.id);
        self.app.travel(24.hours());
        Box::pin(image_updates::run_due(&self.hub())).await?;
        let made = last().await?.filter(|last| Some(last.id) != before);
        if let Some(made) = &made {
            println!("{}\n", made.log.as_deref().unwrap_or_default());
        }

        Ok(made)
    }

    async fn row(&self) -> laravel::Result<ImageUpdate> {
        let service = Service::find_or_fail(self.service.id).await?;
        image_updates::check_now(&self.hub(), &service).await?;
        let row = ImageUpdate::query()
            .filter(ImageUpdate::service_id.eq(self.service.id))
            .first()
            .await?
            .unwrap();
        println!("{} {:?} {:?}", row.state, row.found_digest, row.detail);

        Ok(row)
    }

    fn id(&self, container: &str) -> String {
        let name = format!("{}-{container}", self.service.app_name);
        self.run(&["inspect", "--type", "container", "--format", "{{.Id}}", &name])
    }

    fn release(&self) -> String {
        let name = format!("{}-web", self.service.app_name);
        self.run(&["exec", &name, "cat", "/etc/alpine-release"])
    }
}

async fn updates_on(app: Application, program: &'static str, server_id: Option<u64>) -> laravel::Result<()> {
    let project = create!(Project { name: "Lab" }).await?;
    let service = create!(Service {
        project: &project,
        server_id,
        name: "Probe",
        compose: "",
        app_name: format!("rizzy-probe-maintenance-{}", hub_ops::hex(3)),
    })
    .await?;
    let real = Real { app, program, service };
    let had: Vec<String> = real
        .run(&["images", "--no-trunc", "--quiet"])
        .lines()
        .map(str::to_owned)
        .collect();
    let zone = real.hub().timezone();
    let mut settings = Maintenance::current().await?;
    update!(settings {
        updates_hour: i64::from(laravel::now().with_time_zone(zone).hour())
    })
    .await?;

    let outcome = laravel::task::spawn(scenario(real.app.clone(), program, real.service.clone())).await;

    // Whatever happened, nothing of it stays.
    real.offline(false);
    let ours = format!("label=rizzy.stack={}", real.service.app_name);
    for id in real.run(&["ps", "--all", "--quiet", "--filter", &ours]).lines() {
        real.run(&["rm", "--force", "--volumes", id]);
    }
    let _ = Command::new(program)
        .args(["network", "rm", &real.service.app_name])
        .output();
    for name in [TAG, OLDER] {
        let _ = Command::new(program).args(["rmi", name]).output();
    }
    let left = real.run(&["images", "--no-trunc", "--quiet"]);
    for id in left.lines().filter(|id| !had.iter().any(|had| had == id)) {
        println!("still there: {id}");
        let _ = Command::new(program).args(["rmi", id]).output();
    }

    outcome?
}

async fn scenario(app: Application, program: &'static str, service: Service) -> laravel::Result<()> {
    let real = Real { app, program, service };
    let stays = "trap 'exit 0' TERM; sleep 900 & wait";
    let outdated = || {
        real.run(&["pull", OLDER]);
        real.run(&["tag", OLDER, TAG]);
        real.offline(true);
    };

    // An outdated tag.
    outdated();
    assert_eq!(real.deploy(stays).await?.status, "succeeded");
    real.offline(false);
    assert_eq!(real.release(), "3.17.8");
    assert_eq!(real.row().await?.state, "available");
    let beside = real.id("beside");
    let update = real.night().await?.expect("a newer image is out");
    assert_eq!(update.status, "succeeded");
    assert_eq!(real.release(), "3.17.9");
    assert_eq!(real.id("beside"), beside);
    // The registry's own question: what was just pulled is what the tag points at.
    assert_eq!(real.row().await?.state, "current");
    assert!(real.night().await?.is_none());

    // A newer image that doesn't work here.
    outdated();
    let picky = format!("grep -q 3.17.8 /etc/alpine-release || exit 3; {stays}");
    assert_eq!(real.deploy(&picky).await?.status, "succeeded");
    real.offline(false);
    let old = real.id("web");
    let update = real.night().await?.expect("a newer image is out");
    assert_eq!(update.status, "failed");
    assert_eq!((real.id("web"), real.release()), (old, "3.17.8".to_owned()));
    let row = real.row().await?;
    assert_eq!((row.state.as_str(), row.is_held_back()), ("available", true));
    assert!(real.night().await?.is_none());

    // One built here under the registry's name.
    let folder = BIN.join("build");
    std::fs::create_dir_all(&folder)?;
    std::fs::write(
        folder.join("Dockerfile"),
        format!("FROM {OLDER}\nRUN echo {} > /mine\n", hub_ops::hex(8)),
    )?;
    real.run(&["build", "--tag", TAG, &folder.to_string_lossy()]);
    real.offline(true);
    assert_eq!(real.deploy(stays).await?.status, "succeeded");
    real.offline(false);
    println!(
        "{}",
        real.run(&["image", "inspect", "--format", "{{.RepoDigests}}", TAG])
    );
    let row = real.row().await?;
    assert_eq!(row.state, "unknown");
    assert!(row.detail.unwrap().contains("not pulled from docker.io"));
    assert!(real.night().await?.is_none());

    Ok(())
}

#[laravel::test(app = crate::hub)]
#[ignore]
async fn on_podman(app: Application) -> laravel::Result<()> {
    updates_on(app, "podman", None).await
}

#[laravel::test(app = crate::hub)]
#[ignore]
async fn on_docker(app: Application) -> laravel::Result<()> {
    let server = create!(Server {
        name: "docker",
        host: "docker.example.test",
        username: "me",
        public_key: "",
        status: "ready",
        runtime: "docker",
    })
    .await?;
    assert!(Path::new(&*BIN).exists());

    updates_on(app, "docker", Some(server.id)).await
}
