//! Snapshots, rollbacks and cancelled deploys, against a stand-in for `podman` that remembers
//! which image every container was started from.

use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::Duration;

use app::config::hub::Hub;
use app::models::{Backup, Deployment, Notification, Project, Server, Service, User};
use app::support::deploys::{self, Action};
use app::support::{git, operations, rollbacks};
use laravel::db;
use laravel::http::client;
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

/// Each service has a directory named after its `app_name`, and its images carry that name too.
/// `image-<service>` holds the ID its image name leads to, `containers/` the ID each container
/// runs, `calls` every command. A command that matches a line of `fail` fails, and one that
/// matches `hold` waits until that file is gone. A container of an image in `crashes` exits at once,
/// again and again. `gone` beside them lists the images that are not
/// on the machine.
const PODMAN: &str = r#"#!/bin/sh
here=$(dirname "$0")
for image; do :; done
case "$*" in
    "image inspect --format {{.Id}} "*)
        grep -qxF -- "$image" "$here/gone" 2>/dev/null || { echo "$image"; exit; }
        echo "Error: $image: image not known" >&2; exit 125 ;;
    "rmi "*) echo "$image" >> "$here/gone"; exit ;;
esac
for dir in "$here"/*/; do
    app=$(basename "$dir")
    case "$*" in *"$app"*) ;; *) continue ;; esac
    echo "$*" >> "$dir/calls"
    while [ -e "$dir/hold" ] && echo "$*" | grep -qf "$dir/hold"; do sleep 0.02; done
    if [ -e "$dir/fail" ] && echo "$*" | grep -qf "$dir/fail"; then
        echo "Error: refused by the test" >&2
        exit 125
    fi
    case "$*" in
        "ps "*)
            separator=
            printf '['
            for container in "$dir"/containers/*; do
                [ -e "$container" ] || continue
                service=$(basename "$container")
                state='"State":"running"'
                grep -qxF -- "$(cat "$container")" "$dir/crashes" 2>/dev/null && state='"State":"exited","ExitCode":2,"Restarts":8'
                printf '%s{"Id":"%s","Names":["%s-%s"],"Image":"i","ImageID":"%s",%s,"Labels":{"rizzy.stack":"%s","rizzy.service":"%s"}}' \
                    "$separator" "$service" "$app" "$service" "$(cat "$container")" "$state" "$app" "$service"
                separator=,
            done
            echo ']' ;;
        "run "*)
            service=$(echo "$*" | sed 's/.*--label rizzy.service=\([a-z]*\).*/\1/')
            case "$image" in *"$app"*) image=$(cat "$dir/image-$service") ;; esac
            echo "$image" > "$dir/containers/$service" ;;
        "logs "*) echo "unknown flag: --no-such-flag" ;;
        "rm "*) rm -f "$dir/containers/${image#"$app"-}" ;;
    esac
    exit 0
done
case "$*" in "ps "*) echo '[]' ;; esac
"#;

static BIN: LazyLock<PathBuf> = LazyLock::new(|| {
    use std::os::unix::fs::PermissionsExt;

    let dir = std::env::temp_dir().join(format!("rizzy-rollback-podman-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("podman"), PODMAN).unwrap();
    std::fs::set_permissions(dir.join("podman"), std::fs::Permissions::from_mode(0o755)).unwrap();
    dir
});

fn hub() -> Application {
    app::testing::configure()
        .with_env("HUB_PODMAN", BIN.join("podman").to_string_lossy())
        .create()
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

async fn until(mut done: impl AsyncFnMut() -> laravel::Result<bool>) -> laravel::Result<()> {
    for _ in 0..1500 {
        if done().await? {
            return Ok(());
        }
        laravel::task::sleep(Duration::from_millis(20)).await;
    }
    panic!("it never happened");
}

/// A service with a `db` and a `web` container on the stand-in's machine.
struct Wiki {
    app: Application,
    service: Service,
    dir: PathBuf,
}

impl Wiki {
    async fn new(app: &Application) -> laravel::Result<Self> {
        let project = create!(Project { name: "Lab" }).await?;
        let app_name = Service::app_name_for("Wiki");
        let dir = BIN.join(&app_name);
        std::fs::create_dir_all(dir.join("containers"))?;
        let service = create!(Service {
            project: &project,
            name: "Wiki",
            compose: "",
            app_name,
        })
        .await?;
        let wiki = Self {
            app: app.clone(),
            service,
            dir,
        };
        std::fs::write(wiki.dir.join("image-db"), hub_ops::hex(32))?;

        Ok(wiki)
    }

    fn hub(&self) -> Hub {
        self.app.config().section::<Hub>().clone()
    }

    /// Saves another version of the service: its Compose file and variables name it, and the
    /// `web` image's name leads to another image, whose ID this answers.
    async fn save(&self, version: &str) -> laravel::Result<String> {
        let id = hub_ops::hex(32);
        std::fs::write(self.dir.join("image-web"), &id)?;
        let app_name = &self.service.app_name;
        let mut service = self.service().await?;
        update!(service {
            compose: format!(
                "# {version}\nservices:\n  db:\n    image: registry.test/{app_name}-db:1\n  web:\n    image: registry.test/{app_name}-web:latest\n    depends_on: [db]\n"
            ),
            env: Some(format!("VERSION={version}\nPASSWORD=secret-of-{version}\n")),
        })
        .await?;

        Ok(id)
    }

    async fn deploy(&self) -> laravel::Result<Deployment> {
        let deployment = deploys::start(&self.service().await?, Action::Deploy, self.hub()).await?;
        self.ended(deployment.id).await
    }

    /// Saves and deploys a version: the deployment and the ID of its `web` image.
    async fn release(&self, version: &str) -> laravel::Result<(Deployment, String)> {
        let id = self.save(version).await?;
        let deployment = self.deploy().await?;
        assert_eq!(deployment.status, "succeeded", "{}", deployment.log.unwrap_or_default());

        Ok((deployment, id))
    }

    async fn ended(&self, id: u64) -> laravel::Result<Deployment> {
        until(async || Ok(!Deployment::find_or_fail(id).await?.is_active())).await?;
        Deployment::find_or_fail(id).await
    }

    async fn service(&self) -> laravel::Result<Service> {
        Service::find_or_fail(self.service.id).await
    }

    async fn latest(&self) -> laravel::Result<Deployment> {
        let latest = Deployment::query().order_by(Deployment::id.desc()).first().await?;
        Ok(latest.expect("something was deployed"))
    }

    fn runs(&self, service: &str) -> Option<String> {
        let id = std::fs::read_to_string(self.dir.join("containers").join(service)).ok()?;
        Some(id.trim().to_owned())
    }

    fn calls(&self) -> Vec<String> {
        let calls = std::fs::read_to_string(self.dir.join("calls")).unwrap_or_default();
        calls.lines().map(str::to_owned).collect()
    }

    fn put(&self, file: &str, text: &str) {
        std::fs::write(self.dir.join(file), format!("{text}\n")).unwrap();
    }

    fn take(&self, file: &str) {
        std::fs::remove_file(self.dir.join(file)).unwrap();
    }

    async fn until_called(&self, part: &str) -> laravel::Result<()> {
        until(async || Ok(self.calls().iter().any(|call| call.contains(part)))).await
    }

    async fn post(&self, session: &TestResponse, path: &str) {
        self.app
            .post(path)
            .with_cookies_from(session)
            .from(&format!("/services/{}?tab=deployments", self.service.uuid))
            .await
            .assert_redirect();
    }
}

fn is_gone(image: &str) -> bool {
    std::fs::read_to_string(BIN.join("gone"))
        .unwrap_or_default()
        .lines()
        .any(|line| line == image)
}

#[laravel::test(app = crate::hub)]
async fn a_deploy_keeps_what_it_deployed(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let wiki = Wiki::new(&app).await?;
    let (deployment, web) = wiki.release("one").await?;

    assert!(deployment.compose.as_deref().unwrap().starts_with("# one"));
    assert_eq!(
        deployment.env.as_deref().map(String::as_str),
        Some("VERSION=one\nPASSWORD=secret-of-one\n")
    );
    assert_eq!(deployment.server_id, None);
    assert_eq!(deployment.trigger.as_deref(), Some("manual"));
    let images = &deployment.images.as_ref().expect("read back from the engine").0;
    assert_eq!(images["web"], web);
    assert_eq!(Some(&images["db"]), wiki.runs("db").as_ref());

    let stored: Vec<String> = db::table("deployments").pluck("env").await?;
    assert!(!stored[0].contains("secret-of-one"), "encrypted like the service's own");
    let answer = app
        .get(format!("/deployments/{}/snapshot", deployment.uuid))
        .with_cookies_from(&session)
        .await;
    answer
        .assert_ok()
        .assert_json_path("variables", json!(["PASSWORD", "VERSION"]))
        .assert_json_path("images.web", &web);
    assert!(!answer.text().contains("secret-of-one"));
    let page = app
        .get(format!("/services/{}?tab=deployments", wiki.service.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia();
    page.equals("deployments.rows.0.current", true)
        .equals("deployments.rows.0.rollback", json!(null))
        .missing("deployments.rows.0.env");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_deploy_that_failed_early_keeps_what_ran_before_current(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let wiki = Wiki::new(&app).await?;
    wiki.release("one").await?;
    let row = async |place: u8, current: bool| {
        app.get(format!("/services/{}", wiki.service.uuid))
            .with_cookies_from(&session)
            .await
            .assert_ok()
            .assert_inertia()
            .equals(&format!("deployments.rows.{place}.current"), current);
    };

    wiki.save("two").await?;
    wiki.put("fail", "^pull");
    assert_eq!(wiki.deploy().await?.status, "failed");
    row(1, true).await;

    wiki.put("fail", "^run .*-web ");
    assert_eq!(wiki.deploy().await?.status, "failed");
    row(2, false).await;

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_rollback_runs_the_old_images_and_brings_their_settings_back(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let wiki = Wiki::new(&app).await?;
    let (good, good_web) = wiki.release("one").await?;
    let (_, bad_web) = wiki.release("two").await?;
    assert_eq!(wiki.runs("web"), Some(bad_web));
    git::save_file(&wiki.service, "web/Dockerfile", "FROM alpine\n", None).await?;
    let before = wiki.calls().len();

    app.get(format!("/deployments/{}/rollback", good.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_json_path("reason", json!(null))
        .assert_json_path("compose_differs", true)
        .assert_json_path("undeployed", false)
        .assert_json_path("variables", json!(["PASSWORD", "VERSION"]))
        .assert_json_path("images.0.same", true)
        .assert_json_path("images.1.service", "web")
        .assert_json_path("images.1.same", false);
    wiki.post(&session, &format!("/deployments/{}/rollbacks", good.uuid))
        .await;
    let rollback = wiki.ended(wiki.latest().await?.id).await?;

    let log = rollback.log.clone().unwrap_or_default();
    assert_eq!(rollback.status, "succeeded", "{log}");
    assert_eq!(rollback.trigger.as_deref(), Some("rollback"));
    assert_eq!(rollback.restores_id, Some(good.id));
    assert_eq!(wiki.runs("web"), Some(good_web.clone()));
    let calls = wiki.calls().split_off(before);
    assert!(!calls.iter().any(|call| call.starts_with("pull")), "{calls:?}");
    let start = calls
        .iter()
        .find(|call| call.contains("-web ") && call.starts_with("run"));
    assert!(
        start.is_some_and(|start| start.ends_with(&format!("--pull never {good_web}"))),
        "{calls:?}"
    );

    let service = wiki.service().await?;
    assert!(service.compose.starts_with("# one"));
    assert_eq!(service.variables()["PASSWORD"], "secret-of-one");
    assert_eq!(service.status, "running");
    assert_eq!(git::overrides(&service).await?.len(), 1, "files of its own stay");
    app.get(format!("/services/{}?service-deployments.group=none", service.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("deployments.rows.0.current", true)
        .equals("deployments.rows.0.restores.uuid", good.uuid.to_string())
        .equals("deployments.rows.1.rollback", json!({ "reason": null }))
        .equals(
            "deployments.rows.1.images",
            json!([
                format!("{}-db:1", service.app_name),
                format!("{}-web:latest", service.app_name)
            ]),
        );

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_rollback_is_refused_when_it_cannot_work(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let wiki = Wiki::new(&app).await?;
    let old = create!(Deployment {
        service: &wiki.service,
        status: "succeeded",
        finished_at: laravel::now(),
    })
    .await?;
    let (mut good, web) = wiki.release("one").await?;
    wiki.release("two").await?;
    let count = Deployment::query().count().await?;
    let refused = async |deployment: &Deployment, why: &str| -> laravel::Result<()> {
        let answer = app
            .get(format!("/deployments/{}/rollback", deployment.uuid))
            .with_cookies_from(&session)
            .await;
        answer.assert_ok();
        assert!(answer.text().contains(why), "{}", answer.text());
        wiki.post(&session, &format!("/deployments/{}/rollbacks", deployment.uuid))
            .await;
        assert_eq!(Deployment::query().count().await?, count, "{why}");
        Ok(())
    };

    refused(&old, "from before the hub kept").await?;

    let server = create!(Server {
        name: "nas",
        host: "nas.test",
        public_key: "ssh-ed25519 test",
        username: "egor",
    })
    .await?;
    update!(good {
        server_id: Some(server.id)
    })
    .await?;
    refused(&good, "moved to another server").await?;
    update!(good { server_id: None }).await?;

    let mut service = wiki.service().await?;
    let env = service.env.clone();
    update!(service {
        env: Some("SSO_SLUG=wiki\n")
    })
    .await?;
    refused(&good, "sign-in through Authentik").await?;
    update!(service { env }).await?;

    let known = std::fs::read_to_string(BIN.join("gone")).unwrap_or_default();
    std::fs::write(BIN.join("gone"), format!("{known}{web}\n"))?;
    refused(&good, "images are gone").await?;
    app.get(format!("/services/{}", wiki.service.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia()
        .satisfies("deployments.rows.1.rollback.reason", |reason: String| {
            reason.contains("images are gone")
        });

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_rollback_is_refused_during_a_backup(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    let (good, _) = wiki.release("one").await?;
    let (_, web) = wiki.release("two").await?;
    create!(Backup {
        service: &wiki.service,
        prefix: "wiki",
        trigger: "manual",
        status: "running",
        runner: operations::runner(),
        heartbeat_at: laravel::now(),
    })
    .await?;

    let started = deploys::start_rollback(&wiki.service().await?, &good, wiki.hub()).await?;

    assert!(started.is_none());
    assert_eq!(wiki.runs("web"), Some(web));

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn an_image_that_went_meanwhile_leaves_the_service_as_it_is(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    let (good, old_web) = wiki.release("one").await?;
    let (_, web) = wiki.release("two").await?;
    let known = std::fs::read_to_string(BIN.join("gone")).unwrap_or_default();
    std::fs::write(BIN.join("gone"), format!("{known}{old_web}\n"))?;

    let started = deploys::start_rollback(&wiki.service().await?, &good, wiki.hub()).await?;
    let rollback = wiki.ended(started.expect("nothing else is going on").id).await?;

    assert_eq!(rollback.status, "failed");
    assert!(rollback.log.unwrap_or_default().contains("Nothing was changed"));
    let service = wiki.service().await?;
    assert_eq!(service.status, "running");
    assert!(service.compose.starts_with("# two"));
    assert_eq!(wiki.runs("web"), Some(web));

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn the_images_of_the_last_two_good_versions_stay(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    let (one, first) = wiki.release("one").await?;
    let (_, second) = wiki.release("two").await?;
    // The same version again doesn't push the one before it out...
    let again = wiki.deploy().await?;
    assert_eq!(again.status, "succeeded");
    assert!(!is_gone(&first));

    wiki.save("broken").await?;
    wiki.put("fail", "^run .*-web ");
    assert_eq!(wiki.deploy().await?.status, "failed");
    wiki.take("fail");
    assert!(!is_gone(&first), "a failed deploy removes nothing");

    let (_, third) = wiki.release("three").await?;
    assert!(is_gone(&first));
    assert!(!is_gone(&second));
    assert!(Deployment::find_or_fail(one.id).await?.images_gone);
    let kept = rollbacks::kept_images(None).await?;
    assert_eq!(kept.get(&second).map(String::as_str), Some("Wiki"));
    assert!(kept.contains_key(&third) && !kept.contains_key(&first));
    assert!(rollbacks::kept_images(Some(1)).await?.is_empty());

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_deploy_can_be_cancelled_before_it_touches_a_container(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let wiki = Wiki::new(&app).await?;
    let (_, web) = wiki.release("one").await?;
    wiki.save("two").await?;
    wiki.put("hold", "^pull .*-db");
    let before = wiki.calls().len();

    let deployment = deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub()).await?;
    until(async || Ok(wiki.calls()[before..].iter().any(|call| call.starts_with("pull")))).await?;
    wiki.post(&session, &format!("/deployments/{}/cancels", deployment.uuid))
        .await;
    assert_eq!(
        Deployment::find_or_fail(deployment.id).await?.status,
        "running",
        "a step is not cut off"
    );
    wiki.take("hold");
    let deployment = wiki.ended(deployment.id).await?;

    assert_eq!(deployment.status, "cancelled");
    let log = deployment.log.unwrap_or_default();
    assert!(log.contains("Cancelled before “Pull"), "{log}");
    assert!(log.contains("what ran before still runs"), "{log}");
    assert_eq!(wiki.runs("web"), Some(web));
    let service = wiki.service().await?;
    assert_eq!(service.status, "running");
    assert!(!deploys::busy(&service).await?);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_cancelled_deploy_whose_step_fails_is_cancelled_and_quiet(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    let (_, web) = wiki.release("one").await?;
    let mut service = wiki.service().await?;
    update!(service { auto_rollback: true }).await?;
    let cancelled = async |held: &str| -> laravel::Result<String> {
        wiki.save("two").await?;
        wiki.put("hold", held);
        wiki.put("fail", held);
        let before = wiki.calls().len();
        let mut deployment = deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub()).await?;
        let (command, of) = held.trim_start_matches('^').split_once(".*").unwrap();
        let is_held = |call: &String| call.starts_with(command) && call.contains(of);
        until(async || Ok(wiki.calls()[before..].iter().any(is_held))).await?;
        assert_eq!(deploys::cancel(&mut deployment).await?, deploys::Cancellation::Asked);
        wiki.take("hold");
        let deployment = wiki.ended(deployment.id).await?;
        wiki.take("fail");

        assert_eq!(deployment.status, "cancelled");
        assert_eq!(wiki.latest().await?.id, deployment.id, "no rollback follows");
        Ok(deployment.log.unwrap_or_default())
    };

    let log = cancelled("^pull .*-db").await?;
    assert!(log.contains("refused by the test"), "{log}");
    assert!(log.contains("what ran before still runs"), "{log}");
    assert_eq!(wiki.runs("web"), Some(web));
    assert_eq!(wiki.service().await?.status, "running");

    let log = cancelled("^run .*-db:").await?;
    assert!(log.contains("Some containers were already replaced"), "{log}");
    assert_eq!(wiki.service().await?.status, "failed");

    // A deploy that ends after them and is told of, so theirs would have been by now.
    wiki.put("fail", "^pull");
    assert_eq!(wiki.deploy().await?.status, "failed");
    until(async || Ok(Notification::query().count().await? > 0)).await?;
    let told = Notification::query().pluck(Notification::title).await?;
    assert_eq!(told, ["Wiki: deploy failed"]);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_cancel_that_comes_too_late_hides_no_failure(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    let (_, good) = wiki.release("one").await?;
    let mut service = wiki.service().await?;
    update!(service { auto_rollback: true }).await?;
    // Cancelled while its last container starts, after which nothing asks for a cancel any more.
    let too_late = async || -> laravel::Result<String> {
        wiki.put("hold", "^run .*-web:");
        let before = wiki.calls().len();
        let mut deployment = deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub()).await?;
        let starts_web = |call: &String| call.starts_with("run ") && call.contains("-web:");
        until(async || Ok(wiki.calls()[before..].iter().any(starts_web))).await?;
        assert_eq!(deploys::cancel(&mut deployment).await?, deploys::Cancellation::Asked);
        wiki.take("hold");
        let deployment = wiki.ended(deployment.id).await?;

        let log = deployment.log.unwrap_or_default();
        assert_eq!(deployment.status, "failed", "{log}");
        let rollback = wiki.latest().await?;
        assert!(rollback.restores_id.is_some(), "{log}");
        assert_eq!(wiki.ended(rollback.id).await?.status, "succeeded");
        assert_eq!(wiki.runs("web").as_ref(), Some(&good));
        Ok(log)
    };

    wiki.save("two").await?;
    wiki.put("fail", "^run .*-web:");
    let log = too_late().await?;
    assert!(log.contains("refused by the test"), "{log}");
    wiki.take("fail");

    let crashing = wiki.save("three").await?;
    wiki.put("crashes", &crashing);
    let log = too_late().await?;
    assert!(log.contains("web doesn't stay up"), "{log}");
    let failures = async || {
        Notification::query()
            .filter(Notification::title.eq("Wiki: deploy failed"))
            .count()
            .await
    };
    until(async || Ok(failures().await? == 2)).await?;

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_cancelled_deploy_leaves_no_container_taken_down(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    let (_, web) = wiki.release("one").await?;
    wiki.save("two").await?;
    wiki.put("hold", "^rm .*-db$");

    let mut deployment = deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub()).await?;
    wiki.until_called("rm --force").await?;
    assert_eq!(deploys::cancel(&mut deployment).await?, deploys::Cancellation::Asked);
    wiki.take("hold");
    let mut deployment = wiki.ended(deployment.id).await?;

    assert_eq!(deployment.status, "cancelled");
    let log = deployment.log.clone().unwrap_or_default();
    assert!(log.contains("Cancelled before “Replace web”"), "{log}");
    assert!(log.contains("Already on the new version: db."), "{log}");
    assert!(wiki.runs("db").is_some(), "started again before it stopped");
    assert_eq!(wiki.runs("web"), Some(web));
    assert_eq!(deploys::cancel(&mut deployment).await?, deploys::Cancellation::TooLate);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_rollback_that_touched_no_container_leaves_the_settings(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let wiki = Wiki::new(&app).await?;
    let (good, _) = wiki.release("one").await?;
    let (_, web) = wiki.release("two").await?;
    let untouched = async |rollback: Deployment, status: &str| -> laravel::Result<()> {
        let log = rollback.log.unwrap_or_default();
        assert_eq!(rollback.status, status, "{log}");
        assert!(log.contains("stay as they were before the rollback"), "{log}");
        assert_eq!(wiki.runs("web").as_ref(), Some(&web));
        let service = wiki.service().await?;
        assert!(service.compose.starts_with("# two"));
        assert_eq!(service.variables()["PASSWORD"], "secret-of-two");
        Ok(())
    };

    let before = wiki.calls().len();
    wiki.put("hold", "^network create");
    let started = deploys::start_rollback(&wiki.service().await?, &good, wiki.hub()).await?;
    let mut rollback = started.expect("nothing else is going on");
    until(async || {
        Ok(wiki.calls()[before..]
            .iter()
            .any(|call| call.starts_with("network create")))
    })
    .await?;
    assert_eq!(deploys::cancel(&mut rollback).await?, deploys::Cancellation::Asked);
    wiki.take("hold");
    untouched(wiki.ended(rollback.id).await?, "cancelled").await?;
    assert_eq!(wiki.service().await?.status, "running");

    wiki.put("fail", "^network create");
    let started = deploys::start_rollback(&wiki.service().await?, &good, wiki.hub()).await?;
    let rollback = started.expect("nothing else is going on");
    untouched(wiki.ended(rollback.id).await?, "failed").await?;
    wiki.take("fail");
    app.get(format!(
        "/services/{}?service-deployments.group=none",
        wiki.service.uuid
    ))
    .with_cookies_from(&session)
    .await
    .assert_ok()
    .assert_inertia()
    .equals("deployments.rows.2.current", true);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_rollback_never_overwrites_what_was_saved_while_it_began(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    let (good, _) = wiki.release("one").await?;
    let (_, web) = wiki.release("two").await?;
    let before = wiki.calls().len();
    wiki.put("hold", "^network create");

    let started = deploys::start_rollback(&wiki.service().await?, &good, wiki.hub()).await?;
    let rollback = started.expect("nothing else is going on");
    until(async || {
        Ok(wiki.calls()[before..]
            .iter()
            .any(|call| call.starts_with("network create")))
    })
    .await?;
    let mut service = wiki.service().await?;
    update!(service {
        env: Some("VERSION=two\nSSO_SLUG=wiki\n")
    })
    .await?;
    wiki.take("hold");
    let rollback = wiki.ended(rollback.id).await?;

    assert_eq!(rollback.status, "failed");
    assert!(
        rollback
            .log
            .unwrap_or_default()
            .contains("were changed while this began")
    );
    assert_eq!(wiki.runs("web"), Some(web));
    assert_eq!(wiki.service().await?.variables()["SSO_SLUG"], "wiki");

    Ok(())
}

/// What a restore leaves behind: no container, and a status that is up to the next deploy.
async fn restored(wiki: &Wiki) -> laravel::Result<()> {
    std::fs::remove_file(wiki.dir.join("containers/web"))?;
    std::fs::remove_file(wiki.dir.join("containers/db"))?;
    create!(Deployment {
        service: &wiki.service,
        action: "restore",
        status: "succeeded",
        changed: Some(true),
        finished_at: laravel::now(),
    })
    .await?;

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn cancelling_the_deploy_after_a_restore_says_that_nothing_runs(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    wiki.release("one").await?;
    restored(&wiki).await?;
    assert_eq!(wiki.service().await?.status, "running");
    let before = wiki.calls().len();
    wiki.put("hold", "^pull .*-db");

    let mut deployment = deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub()).await?;
    until(async || Ok(wiki.calls()[before..].iter().any(|call| call.starts_with("pull")))).await?;
    assert_eq!(deploys::cancel(&mut deployment).await?, deploys::Cancellation::Asked);
    wiki.take("hold");
    let deployment = wiki.ended(deployment.id).await?;

    assert_eq!(deployment.status, "cancelled");
    let log = deployment.log.unwrap_or_default();
    assert!(log.contains("None of its containers runs"), "{log}");
    assert_eq!(wiki.runs("web"), None);
    assert_eq!(wiki.service().await?.status, "stopped");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn cancelling_a_queued_deploy_after_a_restore_says_that_nothing_runs(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    wiki.release("one").await?;
    restored(&wiki).await?;
    let mut queued = create!(Deployment {
        service: &wiki.service,
        action: "deploy",
        status: "queued",
        runner: operations::runner(),
        heartbeat_at: laravel::now(),
        changed: Some(false),
    })
    .await?;

    assert_eq!(deploys::cancel(&mut queued).await?, deploys::Cancellation::Ended);

    assert!(queued.log.unwrap_or_default().contains("None of its containers runs"));
    assert_eq!(wiki.service().await?.status, "stopped");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn the_settings_of_a_failed_deploy_can_be_loaded_again(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let wiki = Wiki::new(&app).await?;
    let (good, web) = wiki.release("one").await?;
    wiki.save("two").await?;
    wiki.put("fail", "^run .*-web:latest$");
    let failed = wiki.deploy().await?;
    assert_eq!(failed.status, "failed");
    let undeployed = async |expected: bool| {
        app.get(format!("/deployments/{}/rollback", good.uuid))
            .with_cookies_from(&session)
            .await
            .assert_ok()
            .assert_json_path("undeployed", expected);
    };
    undeployed(false).await;
    let started = deploys::start_rollback(&wiki.service().await?, &good, wiki.hub()).await?;
    let rollback = wiki.ended(started.expect("nothing else is going on").id).await?;
    assert_eq!(rollback.status, "succeeded", "{:?}", rollback.log);
    let mut service = wiki.service().await?;
    assert_eq!(service.variables()["PASSWORD"], "secret-of-one");

    let load = format!("/deployments/{}/settings", failed.uuid);
    let count = Deployment::query().count().await?;
    wiki.post(&session, &load).await;

    service.refresh().await?;
    assert!(service.compose.starts_with("# two"));
    assert_eq!(service.variables()["PASSWORD"], "secret-of-two");
    assert_eq!(wiki.runs("web"), Some(web), "nothing is deployed");
    assert_eq!(Deployment::query().count().await?, count);
    undeployed(false).await;

    // Not over what a running operation works with, nor over another sign-in.
    update!(service {
        env: Some("SSO_SLUG=wiki\n")
    })
    .await?;
    undeployed(true).await;
    wiki.post(&session, &load).await;
    assert_eq!(wiki.service().await?.variables().len(), 1);
    update!(service { env: Some("A=1\n") }).await?;
    let mut running = create!(Deployment {
        service: &wiki.service,
        action: "stop",
        status: "running",
        runner: operations::runner(),
        heartbeat_at: laravel::now(),
    })
    .await?;
    wiki.post(&session, &load).await;
    assert_eq!(wiki.service().await?.variables().len(), 1);
    update!(running { status: "succeeded" }).await?;

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_rollback_cancelled_halfway_says_what_runs_the_older_version(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    let (good, _) = wiki.release("one").await?;
    let (_, web) = wiki.release("two").await?;
    let removals = || {
        let calls = wiki.calls();
        calls
            .iter()
            .filter(|call| call.starts_with("rm ") && call.ends_with("-db"))
            .count()
    };
    let before = removals();
    wiki.put("hold", "^rm .*-db$");

    let started = deploys::start_rollback(&wiki.service().await?, &good, wiki.hub()).await?;
    let mut rollback = started.expect("nothing else is going on");
    until(async || Ok(removals() > before)).await?;
    assert_eq!(deploys::cancel(&mut rollback).await?, deploys::Cancellation::Asked);
    wiki.take("hold");
    let rollback = wiki.ended(rollback.id).await?;

    let log = rollback.log.unwrap_or_default();
    assert!(log.contains("Already on the older version: db."), "{log}");
    assert_eq!(wiki.runs("web"), Some(web));

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_waiting_deploy_is_cancelled_at_once(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    wiki.save("one").await?;
    let mut backup = create!(Backup {
        service: &wiki.service,
        prefix: "wiki",
        trigger: "manual",
        status: "running",
        runner: operations::runner(),
        heartbeat_at: laravel::now(),
    })
    .await?;
    let mut waiting = deploys::start_or_wait(&wiki.service().await?, wiki.hub()).await?;
    assert_eq!(waiting.status, "waiting");

    assert_eq!(deploys::cancel(&mut waiting).await?, deploys::Cancellation::Ended);
    update!(backup { status: "succeeded" }).await?;
    deploys::resume_waiting(&wiki.hub()).await?;

    assert_eq!(wiki.ended(waiting.id).await?.status, "cancelled");
    assert!(!deploys::busy(&wiki.service().await?).await?);
    assert!(wiki.calls().is_empty());

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn only_a_deploy_can_be_cancelled(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let wiki = Wiki::new(&app).await?;
    let stop = create!(Deployment {
        service: &wiki.service,
        action: "stop",
        status: "running",
        runner: operations::runner(),
        heartbeat_at: laravel::now(),
    })
    .await?;

    wiki.post(&session, &format!("/deployments/{}/cancels", stop.uuid))
        .await;

    let stop = Deployment::find_or_fail(stop.id).await?;
    assert_eq!(stop.status, "running");
    assert!(stop.cancel_requested_at.is_none());

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_failed_deploy_rolls_back_once_where_that_is_wanted(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let session = unlocked(&app).await?;
    let wiki = Wiki::new(&app).await?;
    let (good, web) = wiki.release("one").await?;
    app.put(format!("/services/{}/auto-rollback", wiki.service.uuid))
        .with_cookies_from(&session)
        .from(&format!("/services/{}", wiki.service.uuid))
        .json(json!({ "enabled": true }))
        .await
        .assert_redirect();

    // Nothing was replaced yet, so there is nothing to roll back...
    wiki.save("two").await?;
    wiki.put("fail", "^pull");
    assert_eq!(wiki.deploy().await?.status, "failed");
    assert_eq!(wiki.latest().await?.trigger.as_deref(), Some("manual"));

    wiki.put("fail", "^run .*-web:latest$");
    let failed = wiki.deploy().await?;
    assert_eq!(failed.status, "failed");
    until(async || Notification::query().exists().await).await?;
    let rollback = wiki.ended(wiki.latest().await?.id).await?;
    assert_eq!(rollback.restores_id, Some(good.id));
    assert_eq!(rollback.status, "succeeded", "{:?}", rollback.log);
    assert_eq!(wiki.runs("web"), Some(web));
    assert!(wiki.service().await?.compose.starts_with("# one"));
    until(async || {
        Notification::query()
            .filter(Notification::title.eq("Wiki: rolled back to the last good deployment"))
            .exists()
            .await
    })
    .await?;

    // A rollback that fails as well ends there.
    wiki.save("three").await?;
    wiki.put("fail", "^run .*-web ");
    let count = Deployment::query().count().await?;
    wiki.deploy().await?;
    let rollback = wiki.ended(wiki.latest().await?.id).await?;
    assert_eq!(rollback.status, "failed");
    laravel::task::sleep(Duration::from_millis(300)).await;
    assert_eq!(Deployment::query().count().await?, count + 2);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_deploy_whose_container_keeps_exiting_fails_and_rolls_back(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    let (good, good_web) = wiki.release("one").await?;
    let mut service = wiki.service().await?;
    update!(service { auto_rollback: true }).await?;

    let bad_web = wiki.save("two").await?;
    wiki.put("crashes", &bad_web);
    let failed = wiki.deploy().await?;

    assert_eq!(failed.status, "failed");
    let log = failed.log.unwrap_or_default();
    assert!(log.contains("unknown flag: --no-such-flag"), "{log}");
    assert!(
        log.contains("✗ web doesn't stay up: it exited with code 2 and was started again 8 times."),
        "{log}"
    );
    assert!(failed.images.is_none(), "never one to return to");
    let rollback = wiki.latest().await?;
    assert_eq!(rollback.restores_id, Some(good.id));
    assert_eq!(wiki.ended(rollback.id).await?.status, "succeeded");
    assert_eq!(wiki.runs("web"), Some(good_web));

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_failed_deploy_stays_as_it_is_unless_asked(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    wiki.release("one").await?;
    wiki.save("two").await?;
    wiki.put("fail", "^run .*-web ");

    let failed = wiki.deploy().await?;

    assert_eq!(failed.status, "failed");
    assert_eq!(wiki.latest().await?.id, failed.id);
    assert_eq!(wiki.service().await?.status, "failed");

    Ok(())
}

/// The whole way on this machine's Podman: `cargo test --test rollbacks -- --ignored`.
#[laravel::test(app = app::testing::with_real_podman)]
#[ignore]
async fn a_real_service_returns_to_the_image_it_ran(app: Application) -> laravel::Result<()> {
    let project = create!(Project { name: "Lab" }).await?;
    let compose = |tag: &str| {
        format!("services:\n  web:\n    image: mirror.gcr.io/library/alpine:{tag}\n    command: sleep 600\n")
    };
    let app_name = format!("rizzy-probe-w7-rollback-{}", hub_ops::hex(3));
    let service = create!(Service {
        project: &project,
        name: "Probe",
        compose: compose("3.20"),
        app_name: &app_name,
    })
    .await?;
    let hub = app.config().section::<Hub>().clone();
    let ended = async |id: u64| -> laravel::Result<Deployment> {
        until(async || Ok(!Deployment::find_or_fail(id).await?.is_active())).await?;
        Deployment::find_or_fail(id).await
    };
    let runs = async || -> laravel::Result<String> {
        let mut containers = hub.containers().stack_containers(&app_name).await?;
        Ok(containers.remove(0).image_id)
    };

    let good = deploys::start(&service, Action::Deploy, hub.clone()).await?;
    let good = ended(good.id).await?;
    let good_image = runs().await?;
    let mut service = Service::find_or_fail(service.id).await?;
    update!(service {
        compose: compose("3.21")
    })
    .await?;
    let bad = deploys::start(&service, Action::Deploy, hub.clone()).await?;
    ended(bad.id).await?;
    let bad_image = runs().await?;
    let rollback = deploys::start_rollback(&service, &good, hub.clone()).await?;
    let rollback = ended(rollback.expect("nothing else is going on").id).await?;
    let after = runs().await?;
    let removal = deploys::start(&service, Action::Remove { volumes: true }, hub.clone()).await?;
    until(async || Ok(Deployment::find(removal.id).await?.is_none())).await?;

    assert_ne!(good_image, bad_image);
    assert_eq!(rollback.status, "succeeded", "{:?}", rollback.log);
    assert_eq!(after, good_image);

    Ok(())
}

/// A watch of a second, so that a crash loop is given up after twelve.
fn hasty_real_podman() -> Application {
    app::testing::configure()
        .with_env("HUB_PODMAN", "podman")
        .with_env("HUB_DEPLOY_WATCH_SECONDS", "1")
        .create()
}

#[laravel::test(app = crate::hasty_real_podman)]
#[ignore]
async fn a_real_container_that_keeps_exiting_fails_its_deploy(app: Application) -> laravel::Result<()> {
    let project = create!(Project { name: "Lab" }).await?;
    let service = create!(Service {
        project: &project,
        name: "Probe",
        compose: "services:\n  web:\n    image: mirror.gcr.io/library/alpine:3\n    command: sh -c 'echo no such flag; exit 2'\n",
        app_name: format!("rizzy-probe-crash-{}", hub_ops::hex(3)),
    })
    .await?;
    let hub = app.config().section::<Hub>().clone();

    let deployment = deploys::start(&service, Action::Deploy, hub.clone()).await?;
    until(async || Ok(!Deployment::find_or_fail(deployment.id).await?.is_active())).await?;
    let deployment = Deployment::find_or_fail(deployment.id).await?;
    let removal = deploys::start(&service, Action::Remove { volumes: true }, hub.clone()).await?;
    until(async || Ok(Deployment::find(removal.id).await?.is_none())).await?;

    assert_eq!(deployment.status, "failed");
    let log = deployment.log.unwrap_or_default();
    assert!(log.contains("no such flag"), "{log}");
    assert!(
        log.contains("web doesn't stay up: it exited with code 2 and was started again"),
        "{log}"
    );

    Ok(())
}
