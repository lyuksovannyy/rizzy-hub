//! Newer images, looked for and installed at night: what the job does by itself, and everything
//! it leaves alone.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

use app::config::hub::Hub;
use app::models::{Backup, Deployment, ImageChange, ImageUpdate, Maintenance, Notification, S3Destination};
use app::support::deploys;
use app::support::image_updates;
use app::support::notifications::Kind;
use app::support::{operations, rollbacks};
use app::testing::{podman_calls, repositories, with_fake_podman};
use laravel::db::{self, Json, col, values};
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;

mod registry_shelf;
mod wiki;

use registry_shelf::Shelf;
use wiki::{Wiki, commit_during_a_save, hub_with_a_file, until};

const DB: &str = "  db:\n    image: APP-db:1\n    volumes: ['data:/d']\n";
const WEB: &str = "  web:\n    image: APP-web:latest\n    ports: ['8080:80']\n    labels: {rizzy.update: 'true'}\n";
const VOLUMES: &str = "volumes: {data: {}}\n";
/// Any night, five past the hour at which updates start.
const DAY: &str = "2026-12-20";

struct Night {
    app: Application,
    wiki: Wiki,
    shelf: Shelf,
}

impl Night {
    /// The Wiki runs these `services:` since the afternoon, and the registry has the image of its
    /// web server.
    async fn after(app: &Application, services: &str) -> laravel::Result<Self> {
        let podman = app.config().section::<Hub>().podman.clone();
        let wiki = Wiki::on(app, Path::new(&podman)).await?;
        let night = Self {
            app: app.clone(),
            wiki,
            shelf: Shelf::new(),
        };
        night.at("16:00");
        night.publish("web");
        night.wiki.save_compose("one", services).await?;
        let first = night.wiki.deploy().await?;
        assert_eq!(first.status, "succeeded", "{}", log(&first));
        night.falls();

        Ok(night)
    }

    async fn over_the_wiki(app: &Application) -> laravel::Result<Self> {
        Self::after(app, &format!("{DB}{WEB}{VOLUMES}")).await
    }

    fn hub(&self) -> Hub {
        self.wiki.hub()
    }

    /// Goes to a time of the first day, by the hub's clock.
    fn at(&self, time: &str) {
        let zone = self.hub().timezone();
        let time: laravel::time::civil::DateTime = format!("{DAY}T{time}:00").parse().unwrap();
        self.app.travel_to(time.to_zoned_datetime(zone).unwrap());
    }

    fn falls(&self) {
        self.at("16:00");
        self.app.travel(12.hours().minutes(5));
    }

    fn next(&self) {
        self.app.travel(24.hours());
    }

    /// Gives an image of the Wiki a new version, here and in the registry.
    fn publish(&self, service: &str) -> String {
        self.publish_as(service, "latest")
    }

    fn publish_as(&self, service: &str, tag: &str) -> String {
        let id = self.wiki.image(service);
        self.shelf
            .publish(&format!("{}-{service}:{tag}", self.wiki.service.app_name), &id);

        id
    }

    async fn job(&self) -> laravel::Result<()> {
        Box::pin(image_updates::run_due(&self.hub())).await
    }

    /// Runs the job and answers with what it deployed, if anything.
    async fn works(&self) -> laravel::Result<Option<Deployment>> {
        let before = self.wiki.latest().await?.id;
        self.job().await?;

        Ok(Some(self.wiki.latest().await?).filter(|latest| latest.id != before))
    }

    async fn updates(&self) -> laravel::Result<Deployment> {
        let update = self.works().await?.expect("something newer is out");
        assert_eq!(update.trigger.as_deref(), Some("update"));

        Ok(update)
    }

    async fn row(&self, service: &str) -> laravel::Result<ImageUpdate> {
        let row = ImageUpdate::query()
            .filter(ImageUpdate::service_id.eq(self.wiki.service.id))
            .filter(ImageUpdate::compose_service.eq(service))
            .first()
            .await?;

        Ok(row.expect("it was asked about"))
    }

    /// The digests of the image that did not work.
    async fn failed(&self, service: &str) -> laravel::Result<Vec<String>> {
        let failed = self.row(service).await?.failed_digests;

        Ok(failed.map(|Json(digests)| digests).unwrap_or_default())
    }

    async fn state(&self, service: &str) -> laravel::Result<(String, String)> {
        let standings = image_updates::standings(&self.wiki.service().await?).await?;
        let standing = &standings[service];

        Ok((standing.state.clone(), standing.detail.clone().unwrap_or_default()))
    }
}

fn log(deployment: &Deployment) -> &str {
    deployment.log.as_deref().unwrap_or_default()
}

fn digest(id: &str) -> String {
    format!("sha256:{id}")
}

#[laravel::test(app = with_fake_podman)]
async fn a_newer_image_is_installed_and_told_of(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    let new = night.publish("web");

    let update = night.updates().await?;

    assert_eq!(update.status, "succeeded", "{}", log(&update));
    assert_eq!(night.wiki.runs("web").as_ref(), Some(&new));
    assert_eq!(night.state("web").await?.0, "current");
    let images = update.updated_images.unwrap().0;
    assert_eq!(images["web"].to, digest(&new));
    assert_ne!(images["web"].from, Some(digest(&new)));
    let told = Notification::query()
        .order_by(Notification::id.desc())
        .first()
        .await?
        .unwrap();
    assert_eq!((told.kind, told.status.as_str()), (Kind::Deploys, "ok"));
    assert_eq!(told.title, "Wiki: web was updated");

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn an_edit_nobody_deployed_stays_saved_and_does_not_go_live(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    let edited = format!("{DB}{WEB}{VOLUMES}").replace("8080", "9090");
    night.wiki.save_compose("edited", &edited).await?;
    let saved = night.wiki.service().await?;
    let new = night.publish("web");

    let update = night.updates().await?;

    assert_eq!(update.status, "succeeded", "{}", log(&update));
    assert_eq!(night.wiki.runs("web"), Some(new));
    assert_eq!(night.wiki.about("web", "ports").as_deref(), Some("8080:80"));
    let service = night.wiki.service().await?;
    assert_eq!(service.compose, saved.compose);
    assert_eq!(service.env, saved.env);

    Ok(())
}

fn git(folder: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(folder)
        .args(["-c", "user.name=Me", "-c", "user.email=me@example.test"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env_remove("GIT_DIR")
        .output()
        .unwrap();
    assert!(output.status.success(), "{args:?}: {output:?}");
}

#[laravel::test(app = with_fake_podman)]
async fn what_a_failed_deploy_fetched_does_not_go_live(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    let folder = repositories(&app).join("me/wiki");
    std::fs::create_dir_all(&folder)?;
    git(&folder, &["init", "--quiet", "--initial-branch=main"]);
    git(&folder, &["config", "uploadpack.allowFilter", "true"]);
    let compose = night.wiki.service().await?.compose;
    let commit = |text: &str| {
        std::fs::write(folder.join("compose.yaml"), text).unwrap();
        git(&folder, &["add", "."]);
        git(&folder, &["commit", "--quiet", "--message", "Change"]);
    };
    commit(&compose);
    let mut service = night.wiki.service().await?;
    update!(service {
        git_url: Some("https://git.example.test/me/wiki".to_owned()),
        branch: Some("main".to_owned()),
        compose_path: Some("compose.yaml".to_owned()),
    })
    .await?;
    night.at("17:00");
    let good = night.wiki.deploy().await?;
    assert_eq!(good.status, "succeeded", "{}", log(&good));
    commit(&compose.replace("8080", "9090"));
    night.wiki.put("fail", "^create");
    assert_eq!(night.wiki.deploy().await?.status, "failed");
    night.wiki.take("fail");
    let fetched = night.wiki.service().await?.compose;
    assert!(fetched.contains("9090"), "{fetched}");
    // Whoever fetches now finds nothing.
    std::fs::remove_dir_all(&folder)?;
    let new = night.publish("web");
    night.falls();

    let update = night.updates().await?;

    assert_eq!(update.status, "succeeded", "{}", log(&update));
    assert_eq!(night.wiki.runs("web"), Some(new));
    assert_eq!(night.wiki.about("web", "ports").as_deref(), Some("8080:80"));
    assert_eq!(update.commit, good.commit);
    assert!(!log(&update).contains("Fetch"), "{}", log(&update));
    assert_eq!(night.wiki.service().await?.compose, fetched);

    Ok(())
}

/// A web server whose tag is a full version, in a file with things of its own.
const VERSIONED: &str = "  db:\n    image: APP-db:1\n  web:\n    image: 'APP-web:1.27.3' # the one we tested\n    \
                         labels: {rizzy.update: patch}\n\n    environment:\n        ODD:   'spacing'\n";

#[laravel::test(app = with_fake_podman)]
async fn a_patch_version_changes_one_line_of_the_saved_file(app: Application) -> laravel::Result<()> {
    let night = Night::after(&app, VERSIONED).await?;
    let old = night.wiki.runs("web").unwrap();
    let repository = format!("{}-web", night.wiki.service.app_name);
    night.shelf.publish(&format!("{repository}:1.27.3"), &old);
    // Saved meanwhile, and not deployed.
    let edited = VERSIONED.replace("'spacing'", "'other'");
    night.wiki.save_compose("edited", &edited).await?;
    let saved = night.wiki.service().await?.compose;
    let new = night.publish_as("web", "1.27.10");
    night.shelf.publish(&format!("{repository}:1.28.0"), &hub_ops::hex(32));

    let update = night.updates().await?;

    assert_eq!(update.status, "succeeded", "{}", log(&update));
    assert_eq!(night.wiki.runs("web"), Some(new));
    assert!(night.wiki.about("web", "reference").unwrap().ends_with(":1.27.10"));
    assert!(update.compose.unwrap().contains("'spacing'"), "the edit is not live");
    assert_eq!(
        night.wiki.service().await?.compose,
        saved.replace("1.27.3", "1.27.10"),
        "one line, and nothing else in it"
    );
    let told = Notification::query().order_by(Notification::id.desc()).first().await?;
    assert_eq!(
        told.and_then(|told| told.body),
        Some(format!("web runs registry.test/{repository}:1.27.10 now."))
    );
    assert_eq!(night.state("web").await?.0, "current");

    // It moved on, so there is nothing left to do.
    night.next();
    assert!(night.works().await?.is_none());

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn a_version_changed_by_hand_meanwhile_stays(app: Application) -> laravel::Result<()> {
    let night = Night::after(&app, VERSIONED).await?;
    let old = night.wiki.runs("web").unwrap();
    let repository = format!("{}-web", night.wiki.service.app_name);
    night.shelf.publish(&format!("{repository}:1.27.3"), &old);
    night
        .wiki
        .save_compose("edited", &VERSIONED.replace("1.27.3", "1.28.0"))
        .await?;
    let saved = night.wiki.service().await?.compose;
    night.publish_as("web", "1.27.4");

    let update = night.updates().await?;

    assert_eq!(update.status, "succeeded", "{}", log(&update));
    assert_eq!(night.wiki.service().await?.compose, saved);
    assert!(
        log(&update).contains("web was changed in the saved Compose file"),
        "{}",
        log(&update)
    );

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn another_image_with_the_same_version_stays_as_saved(app: Application) -> laravel::Result<()> {
    let night = Night::after(&app, VERSIONED).await?;
    let old = night.wiki.runs("web").unwrap();
    let repository = format!("{}-web", night.wiki.service.app_name);
    night.shelf.publish(&format!("{repository}:1.27.3"), &old);
    let fork = VERSIONED.replace("APP-web", "ghcr.io/two/web");
    night.wiki.save_compose("edited", &fork).await?;
    let saved = night.wiki.service().await?.compose;
    night.publish_as("web", "1.27.4");

    let update = night.updates().await?;

    assert_eq!(update.status, "succeeded", "{}", log(&update));
    assert_eq!(night.wiki.service().await?.compose, saved);
    assert!(
        log(&update).contains("web was changed in the saved Compose file"),
        "{}",
        log(&update)
    );

    Ok(())
}

#[laravel::test(app = hub_with_a_file)]
async fn a_save_at_the_commit_of_an_update_is_not_overwritten(app: Application) -> laravel::Result<()> {
    app.command("migrate --force").await.assert_successful();
    let wiki = Wiki::new(&app).await?;
    wiki.save_compose("one", "  web:\n    image: APP-web:1.27.3\n").await?;
    let image = format!("registry.test/{}-web", wiki.service.app_name);
    let change = json!({ "service": "web", "image": image, "from": "1.27.3", "to": "1.27.4" });
    let held = json!({
        "phase": "commit", "status": "running", "save": { "kind": "versions", "changes": [change] },
    });
    let update = create!(Deployment {
        service: &wiki.service,
        action: "deploy",
        trigger: "update",
        status: "running",
        runner: operations::runner(),
        heartbeat_at: laravel::now(),
        held: Some(held.to_string()),
        changed: Some(true),
    })
    .await?;

    let update = commit_during_a_save(&wiki, update, "# one", "# edited").await?;

    assert_eq!(update.status, "succeeded", "{}", log(&update));
    let saved = wiki.service().await?.compose;
    assert!(saved.starts_with("# edited"), "{saved}");
    assert!(saved.contains("web:1.27.4"), "both are there: {saved}");

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn an_update_is_not_claimed_for_a_version_that_no_longer_runs(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    let checked = night.wiki.latest().await?.id;
    let running = night.wiki.deploy().await?;
    let service = night.wiki.service().await?;
    let images = BTreeMap::from([(
        "web".to_owned(),
        ImageChange {
            image: "web:latest".into(),
            from: None,
            to: digest(&night.wiki.image("web")),
            version: None,
        },
    )]);

    assert!(
        deploys::claim_update(&service, checked, images.clone())
            .await?
            .is_none()
    );
    assert_eq!(night.wiki.latest().await?.id, running.id, "no row is left");
    assert!(!deploys::busy(&service).await?);

    let claimed = deploys::claim_update(&service, running.id, images).await?;
    assert!(claimed.is_some_and(|claimed| claimed.updated_images.is_some()));

    Ok(())
}

/// The file whose patterns hold commands that name no service.
fn hold(night: &Night, pattern: &str) {
    let file = Path::new(&night.hub().podman).with_file_name("hold");
    // In one piece: an empty file would hold nothing.
    std::fs::write(file.with_extension("new"), format!("{pattern}\n")).unwrap();
    std::fs::rename(file.with_extension("new"), file).unwrap();
}

fn let_go(night: &Night) {
    std::fs::remove_file(Path::new(&night.hub().podman).with_file_name("hold")).unwrap();
}

/// Begins a check and holds it where it asks the machine about its images. Nothing else is held, as
/// long as there is another image by the time somebody asks.
async fn a_check_that_waits(
    night: &Night,
    check: impl Future<Output = laravel::Result<()>> + Send + 'static,
) -> laravel::Result<tokio::task::JoinHandle<laravel::Result<()>>> {
    const QUESTION: &str = "image inspect sha256:";
    let question = |call: &String| call.starts_with("image inspect") && !call.contains("--format");
    let before = podman_calls(&night.app).len();
    hold(night, "^image inspect [0-9a-f]");
    let check = laravel::task::spawn(check);
    let asked = async || -> laravel::Result<Option<String>> {
        Ok(podman_calls(&night.app).split_off(before).into_iter().find(question))
    };
    until(async || Ok(asked().await?.is_some())).await?;
    hold(night, &format!("^{}$", asked().await?.unwrap_or(QUESTION.into())));
    std::fs::create_dir_all(
        Path::new(&night.hub().podman)
            .with_file_name("images")
            .join(hub_ops::hex(32)),
    )?;

    Ok(check)
}

#[laravel::test(app = with_fake_podman)]
async fn switching_updates_off_during_the_check_counts(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    let old = night.wiki.runs("web");
    night.publish("web");
    let before = night.wiki.latest().await?.id;
    // The other containers of the machine were looked at already.
    let mut maintenance = Maintenance::current().await?;
    update!(maintenance {
        updates_checked_at: Some(laravel::now().timestamp())
    })
    .await?;
    let hub = night.hub();
    let check = a_check_that_waits(&night, async move { Box::pin(image_updates::run_due(&hub)).await }).await?;

    let off = format!("{DB}{WEB}{VOLUMES}").replace("rizzy.update: 'true'", "rizzy.update: 'false'");
    night.wiki.save_compose("off", &off).await?;
    let_go(&night);
    check.await??;

    assert_eq!(night.wiki.latest().await?.id, before);
    assert_eq!(night.wiki.runs("web"), old);

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn a_check_does_not_undo_what_a_rollback_noted_meanwhile(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    let good = night.wiki.latest().await?;
    let unwanted = night.publish("web");
    night.updates().await?;
    app.travel(8.hours());
    roll_back(&night, &good).await?;
    // He gives it a second try, and a check begins just then.
    assert_eq!(night.wiki.deploy().await?.status, "succeeded");
    assert_eq!(night.wiki.runs("web").as_ref(), Some(&unwanted));
    let (hub, service) = (night.hub(), night.wiki.service().await?);
    let check = a_check_that_waits(&night, async move {
        Box::pin(image_updates::check_now(&hub, &service)).await.map(drop)
    })
    .await?;

    roll_back(&night, &good).await?;
    let_go(&night);
    check.await??;

    let row = night.row("web").await?;
    let rejected = row.rolled_back.clone().expect("he went back from it twice").0;
    assert!(rejected.digests.contains(&digest(&unwanted)));
    assert_eq!((row.state.as_str(), row.checked_at), ("unknown", None));
    app.travel(16.hours());
    assert!(night.works().await?.is_none());
    assert!(night.row("web").await?.is_held_back());

    Ok(())
}

/// Runs the job, and moves the tag of the web server to another image while the hub pulls it.
async fn updates_while_the_tag_moves(night: &Night, to: &str) -> laravel::Result<Deployment> {
    night.wiki.put("hold", "^pull");
    let before = night.wiki.calls().len();
    let hub = night.hub();
    let job = laravel::task::spawn(async move { Box::pin(image_updates::run_due(&hub)).await });
    until(async || Ok(night.wiki.calls()[before..].iter().any(|call| call.starts_with("pull")))).await?;
    night.wiki.put("image-web", to);
    night
        .shelf
        .publish(&format!("{}-web:latest", night.wiki.service.app_name), to);
    night.wiki.take("hold");
    job.await??;

    night.wiki.latest().await
}

#[laravel::test(app = with_fake_podman)]
async fn an_image_the_tag_moved_to_meanwhile_is_the_one_to_blame(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    let old = night.wiki.runs("web");
    night.publish("web");
    let bad = hub_ops::hex(32);
    night.wiki.put("crashes", &bad);

    let update = updates_while_the_tag_moves(&night, &bad).await?;

    assert_eq!(update.status, "failed", "{}", log(&update));
    assert_eq!(update.updated_images.unwrap().0["web"].to, digest(&bad));
    assert_eq!(night.failed("web").await?, [digest(&bad)]);
    assert_eq!(night.wiki.runs("web"), old);
    night.next();
    assert!(night.works().await?.is_none(), "it isn't tried a second time");

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn a_bad_image_is_known_by_each_of_its_digests(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    night.publish("web");
    let bad = hub_ops::hex(32);
    night.wiki.put("crashes", &bad);
    // The machine pulled the same image before, under another index.
    let other = digest(&"0".repeat(64));
    let image = Path::new(&night.hub().podman).with_file_name("images").join(&bad);
    std::fs::create_dir_all(&image)?;
    let digests = [&other, &digest(&bad)].map(|digest| format!("registry.test/app@{digest}"));
    std::fs::write(image.join("digests"), serde_json::to_string(&digests)?)?;

    let update = updates_while_the_tag_moves(&night, &bad).await?;

    assert_eq!(update.status, "failed", "{}", log(&update));
    night.next();
    assert!(night.works().await?.is_none(), "it isn't tried a second time");
    assert!(night.row("web").await?.is_held_back());

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn a_tag_that_moves_back_to_what_somebody_left_is_not_installed(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    let good = night.wiki.latest().await?;
    let unwanted = night.publish("web");
    night.updates().await?;
    app.travel(8.hours());
    roll_back(&night, &good).await?;
    let runs = night.wiki.runs("web");
    app.travel(16.hours());
    night.publish("web");

    let update = updates_while_the_tag_moves(&night, &unwanted).await?;

    assert_eq!(update.trigger.as_deref(), Some("update"));
    assert_eq!(update.status, "failed");
    assert!(log(&update).contains("somebody went back from"), "{}", log(&update));
    assert_eq!(night.wiki.runs("web"), runs);
    assert_eq!(night.wiki.service().await?.status, "running");
    assert!(night.failed("web").await?.is_empty());

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn a_version_the_repository_names_is_only_reported(app: Application) -> laravel::Result<()> {
    let night = Night::after(&app, VERSIONED).await?;
    let old = night.wiki.runs("web").unwrap();
    night
        .shelf
        .publish(&format!("{}-web:1.27.3", night.wiki.service.app_name), &old);
    night.publish_as("web", "1.27.4");
    let mut service = night.wiki.service().await?;
    update!(service {
        git_url: Some("https://git.example.test/me/wiki".to_owned()),
        branch: Some("main".to_owned()),
        compose_path: Some("compose.yaml".to_owned()),
    })
    .await?;

    assert!(night.works().await?.is_none());

    let (state, detail) = night.state("web").await?;
    assert_eq!(state, "available");
    assert!(
        detail.ends_with("1.27.4 is out. Change the version in the repository, or override the file."),
        "{detail}"
    );
    let standings = image_updates::standings(&night.wiki.service().await?).await?;
    assert!(standings["web"].blocked, "nobody can press it either");
    let refused = image_updates::start(&night.hub(), &night.wiki.service().await?, &["web".into()], false).await?;
    assert!(refused.unwrap_err().contains("Change the version in the repository"));

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn a_neighbour_that_did_not_ask_is_not_touched(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    let other_db = format!("{DB}    environment: {{MODE: other}}\n{WEB}{VOLUMES}");
    night.wiki.save_compose("edited", &other_db).await?;
    let about = || ["id", "image", "state", "starts", "restart"].map(|what| night.wiki.about("db", what));
    let db = about();
    night.publish("db");
    night.publish("web");
    let before = night.wiki.calls().len();

    let update = night.updates().await?;

    assert_eq!(update.status, "succeeded", "{}", log(&update));
    assert_eq!(about(), db);
    let calls = night.wiki.calls().split_off(before);
    let db_calls: Vec<&String> = calls
        .iter()
        .filter(|call| {
            ["pull", "create", "stop", "start", "rm", "restart", "rename"]
                .iter()
                .any(|verb| call.starts_with(verb))
        })
        // The random end of the app name may begin with `db` too.
        .filter(|call| call.contains(&format!("{}-db", night.wiki.service.app_name)))
        .collect();
    assert!(db_calls.is_empty(), "{db_calls:#?}");
    let asked_about_db = night
        .shelf
        .http
        .sent()
        .iter()
        .any(|request| request.url().contains("-db/"));
    assert!(!asked_about_db);

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn an_image_that_did_not_work_is_not_tried_again_and_a_new_one_is(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    let old = night.wiki.runs("web");
    let bad = night.publish("web");
    night.wiki.put("crashes", &bad);

    let update = night.updates().await?;
    assert_eq!(update.status, "failed");
    assert_eq!(night.wiki.runs("web"), old, "the old one runs");
    assert_eq!(night.failed("web").await?, [digest(&bad)]);
    assert_eq!(night.state("web").await?.0, "available", "never up to date");
    // It is told of beside the deploy.
    until(async || Notification::query().exists().await).await?;
    let one = Notification::query().count().await?;
    assert_eq!(one, 1, "the failed deploy is told of once");

    // On this machine the tag names the bad image by now, and still it isn't what runs.
    night.next();
    assert!(night.works().await?.is_none());
    let row = night.row("web").await?;
    assert_eq!((row.state.as_str(), row.is_held_back()), ("available", true));

    let good = night.publish("web");
    night.next();
    let update = night.updates().await?;
    assert_eq!(update.status, "succeeded", "{}", log(&update));
    assert_eq!(night.wiki.runs("web"), Some(good));
    assert!(night.failed("web").await?.is_empty());

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn an_image_that_took_the_hub_down_with_it_is_not_tried_again(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    let old = night.wiki.runs("web");
    let bad = night.publish("web");
    // The hub is gone while the new image starts for the first time.
    night.wiki.put("hold", "^start next\\.");
    let before = night.wiki.calls().len();
    let hub = night.hub();
    let job = laravel::task::spawn(async move { Box::pin(image_updates::run_due(&hub)).await });
    until(async || {
        Ok(night.wiki.calls()[before..]
            .iter()
            .any(|call| call.starts_with("start next.")))
    })
    .await?;
    let cut = night.wiki.latest().await?;
    let row = Deployment::query().filter(Deployment::id.eq(cut.id));
    update!(row {
        runner: Some("scheduler-of-before/1"),
        heartbeat_at: Some(laravel::now().timestamp() - 10.minutes()),
    })
    .await?;
    night.wiki.take("hold");
    job.await??;
    assert!(Deployment::find_or_fail(cut.id).await?.is_active(), "nobody ended it");

    app.tick("cut-off-rollouts").await?;
    let ended = night.wiki.ended(cut.id).await?;

    assert_eq!(ended.status, "failed", "{}", log(&ended));
    assert_eq!(night.wiki.runs("web"), old);
    assert_eq!(night.failed("web").await?, [digest(&bad)]);
    night.next();
    assert!(night.works().await?.is_none());

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn a_pull_that_failed_marks_nothing_and_comes_again(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    let new = night.publish("web");
    night.wiki.put("fail", "^pull");

    let update = night.updates().await?;
    assert_eq!(update.status, "failed");
    let row = night.row("web").await?;
    assert!(row.failed_digests.is_none() && row.failed_version.is_none());
    assert_eq!(night.state("web").await?.0, "available");

    // Not again in the same night.
    app.travel(15.minutes());
    assert!(night.works().await?.is_none());
    night.wiki.take("fail");
    night.next();
    assert_eq!(night.updates().await?.status, "succeeded");
    assert_eq!(night.wiki.runs("web"), Some(new));

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn what_the_machine_refuses_blames_no_image(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    let new = night.publish("web");
    for (refused, answer) in [
        ("^create", "no space left on device"),
        ("^start next", "listen tcp 0.0.0.0:8080: bind: address already in use"),
    ] {
        night.wiki.put("fail", refused);
        night.wiki.put("says", answer);
        assert_eq!(night.updates().await?.status, "failed", "{refused}");
        assert!(night.failed("web").await?.is_empty(), "{refused}");
        night.next();
    }
    // An image without its program is no trouble of the machine.
    night.wiki.put("says", "executable file `serve` not found in $PATH");
    night.updates().await?;
    assert_eq!(night.failed("web").await?, [digest(&new)]);

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn a_machine_that_went_silent_blames_no_image(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    let old = night.wiki.runs("web");
    let new = night.publish("web");
    night.wiki.put("hold", "^start next\\.");
    let before = night.wiki.calls().len();
    let hub = night.hub();
    let job = laravel::task::spawn(async move { Box::pin(image_updates::run_due(&hub)).await });
    until(async || {
        Ok(night.wiki.calls()[before..]
            .iter()
            .any(|call| call.starts_with("start next.")))
    })
    .await?;
    // The new one starts, and then nobody can see whether it stays up.
    night.wiki.put("fail", "^ps");
    night.wiki.take("hold");
    job.await??;
    assert!(night.failed("web").await?.is_empty());
    night.wiki.take("fail");
    let cut = night.wiki.latest().await?.id;
    app.tick("cut-off-rollouts").await?;
    assert_eq!(night.wiki.ended(cut).await?.status, "failed");
    assert_eq!(night.wiki.runs("web"), old);

    night.next();
    assert_eq!(night.updates().await?.status, "succeeded");
    assert_eq!(night.wiki.runs("web"), Some(new));

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn of_two_images_only_the_broken_one_is_marked(app: Application) -> laravel::Result<()> {
    let api = WEB.replace("web", "api").replace("8080", "8081");
    let night = Night::after(&app, &format!("{DB}{api}{WEB}{VOLUMES}")).await?;
    let first_api = night.wiki.image("api");
    let night_app = &night.wiki.service.app_name;
    // The API's first image was never published, so the deploy above ran a made-up one.
    night.shelf.publish(&format!("{night_app}-api:latest"), &first_api);
    night.at("17:00");
    assert_eq!(night.wiki.deploy().await?.status, "succeeded");
    night.falls();
    let good = night.publish("api");
    let bad = night.publish("web");
    night.wiki.put("crashes", &bad);

    let update = night.updates().await?;
    assert_eq!(update.status, "failed");
    assert_eq!(update.updated_images.as_ref().unwrap().0.len(), 2);
    assert_eq!(night.failed("web").await?, [digest(&bad)]);
    assert!(night.failed("api").await?.is_empty());

    // The good one isn't held back by its neighbour.
    night.next();
    let update = night.updates().await?;
    assert_eq!(update.status, "succeeded", "{}", log(&update));
    assert_eq!(night.wiki.runs("api"), Some(good));
    assert_eq!(night.failed("web").await?, [digest(&bad)]);

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn an_update_somebody_stopped_blames_no_image(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    night.publish("web");
    night.wiki.put("hold", "^start next\\.");
    let before = night.wiki.calls().len();
    let hub = night.hub();
    let job = laravel::task::spawn(async move { Box::pin(image_updates::run_due(&hub)).await });
    until(async || {
        Ok(night.wiki.calls()[before..]
            .iter()
            .any(|call| call.starts_with("start next.")))
    })
    .await?;
    let mut update = night.wiki.latest().await?;
    deploys::cancel(&mut update).await?;
    night.wiki.take("hold");
    job.await??;

    assert_eq!(night.wiki.ended(update.id).await?.status, "cancelled");
    assert!(night.failed("web").await?.is_empty());

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn a_question_without_an_answer_never_says_up_to_date(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    night.job().await?;
    assert_eq!(night.state("web").await?.0, "current");
    night.shelf.is_away(true);
    night.next();

    assert!(night.works().await?.is_none());

    let (state, detail) = night.state("web").await?;
    assert_eq!(state, "unknown");
    assert!(detail.starts_with("Could not check: "), "{detail}");

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn an_image_that_did_not_come_from_the_registry_is_not_compared(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    // Built on the machine under the registry's name.
    let own = night.wiki.image("web");
    night.at("17:00");
    assert_eq!(night.wiki.deploy().await?.status, "succeeded");
    assert_eq!(night.wiki.runs("web"), Some(own));
    night.falls();

    assert!(night.works().await?.is_none());

    let (state, detail) = night.state("web").await?;
    assert_eq!(state, "unknown");
    assert_eq!(
        detail,
        "This image was not pulled from registry.test, so there is nothing to compare it with."
    );

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn what_has_no_newer_image_says_why(app: Application) -> laravel::Result<()> {
    let label = "    labels: {rizzy.update: 'true'}\n";
    let pinned = format!("registry.test/app@sha256:{}", "a".repeat(64));
    let services = format!(
        "  own:\n    image: localhost/own:1\n{label}  pinned:\n    image: {pinned}\n{label}  \
         once:\n    image: APP-once:1\n    restart: 'no'\n{label}{WEB}"
    );
    let night = Night::after(&app, &services).await?;
    std::fs::write(night.wiki.path("once").join("state"), "stopped\n")?;

    assert!(night.works().await?.is_none());

    for (service, why) in [
        ("own", "made on the machine"),
        ("pinned", "pinned to one digest"),
        ("once", "doesn't run"),
    ] {
        let (state, detail) = night.state(service).await?;
        assert_eq!(state, "unknown", "{service}");
        assert!(detail.contains(why), "{service}: {detail}");
    }

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn a_service_the_hub_knows_no_deploy_of_is_left_alone(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    night.publish("web");
    let mut current = rollbacks::current(&night.wiki.service().await?).await?.unwrap();
    update!(current {
        containers: None::<String>
    })
    .await?;

    assert!(night.works().await?.is_none());

    let (state, detail) = night.state("web").await?;
    assert_eq!(state, "unknown");
    assert!(detail.contains("Deploy it once more"), "{detail}");

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn nothing_is_updated_while_a_neighbour_is_down(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    let old = night.wiki.runs("web");
    night.publish("web");
    std::fs::write(night.wiki.path("db").join("state"), "stopped\n")?;

    assert!(night.works().await?.is_none());

    assert_eq!(night.wiki.runs("web"), old);
    let (state, detail) = night.state("web").await?;
    assert_eq!(state, "available");
    assert_eq!(detail, "db doesn't run, and an update needs all of the service.");

    Ok(())
}

/// A server that nothing starts again is down when it ended, and a job is through.
#[laravel::test(app = with_fake_podman)]
async fn a_server_that_ended_holds_an_update_back_and_a_job_does_not(app: Application) -> laravel::Result<()> {
    for (port, is_server) in [("    ports: ['8090:80']\n", true), ("", false)] {
        let once = format!("  once:\n    image: APP-once:1\n    restart: 'no'\n{port}");
        let night = Night::after(&app, &format!("{once}{WEB}")).await?;
        let new = night.publish("web");
        std::fs::write(night.wiki.path("once").join("state"), "stopped\n")?;

        let update = night.works().await?;

        assert_eq!(update.is_none(), is_server);
        assert_eq!(night.wiki.runs("web") == Some(new), !is_server);
        let (_, detail) = night.state("web").await?;
        assert_eq!(
            detail == "once doesn't run, and an update needs all of the service.",
            is_server,
            "{detail}"
        );
        night.wiki.removed().await?;
    }

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn a_container_with_an_unnamed_volume_is_only_reported(app: Application) -> laravel::Result<()> {
    let web = format!("{WEB}    volumes: ['/data']\n");
    let night = Night::after(&app, &web).await?;
    night.publish("web");

    assert!(night.works().await?.is_none());

    let (state, detail) = night.state("web").await?;
    assert_eq!(state, "available");
    assert_eq!(
        detail,
        "web keeps data at /data in a volume without a name, and an update deletes that. The hub only does it when you \
         ask."
    );

    // Not even a person does it without having read what it costs.
    let service = night.wiki.service().await?;
    let shown = image_updates::standings(&service).await?;
    assert_eq!(shown["web"].loses.as_deref(), Some("/data"));
    let old = night.wiki.runs("web");
    let refused = image_updates::start(&night.hub(), &service, &["web".into()], false).await?;
    assert_eq!(
        refused.unwrap_err(),
        "Nothing was updated: it deletes what web keeps at /data, and nobody agreed to that."
    );
    assert_eq!(night.wiki.runs("web"), old);
    let started = image_updates::start(&night.hub(), &service, &["web".into()], true).await?;
    let update = night.wiki.ended(started.expect("he agreed").id).await?;
    assert_eq!(update.status, "succeeded", "{}", log(&update));

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn an_old_podman_updates_nothing_that_keeps_data(app: Application) -> laravel::Result<()> {
    let web = format!("{WEB}    volumes: ['files:/data']\nvolumes: {{files: {{}}}}\n");
    let night = Night::after(&app, &web).await?;
    std::fs::write(Path::new(&night.hub().podman).with_file_name("version"), "4.9.3\n")?;
    night.publish("web");

    assert!(night.works().await?.is_none());

    let (state, detail) = night.state("web").await?;
    assert_eq!(state, "available");
    assert!(detail.contains("Podman before 5.1"), "{detail}");

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn without_the_label_nobody_is_asked(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    night.publish("web");
    // Switched off in the saved file: that counts from now on, deployed or not.
    let off = format!("{DB}{WEB}{VOLUMES}").replace("rizzy.update: 'true'", "rizzy.update: 'false'");
    night.wiki.save_compose("off", &off).await?;

    assert!(night.works().await?.is_none());

    assert_eq!(night.shelf.questions(), 0);
    assert_eq!(ImageUpdate::query().count().await?, 0);

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn a_stopped_service_is_left_alone(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    night.publish("web");
    let mut service = night.wiki.service().await?;
    update!(service { status: "stopped" }).await?;

    assert!(night.works().await?.is_none());
    assert_eq!(night.shelf.questions(), 0);

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn a_busy_service_comes_up_again_later_that_night(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    let new = night.publish("web");
    let mut busy = create!(Deployment {
        service: &night.wiki.service,
        action: "restart",
        trigger: "manual",
        status: "running",
        runner: operations::runner(),
        heartbeat_at: laravel::now(),
        changed: Some(false),
    })
    .await?;

    night.job().await?;
    assert_eq!(night.shelf.questions(), 0);
    update!(busy {
        status: "cancelled",
        finished_at: laravel::now()
    })
    .await?;
    app.travel(15.minutes());
    night.updates().await?;
    assert_eq!(night.wiki.runs("web"), Some(new));

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn the_update_waits_for_the_backup_of_the_night(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    let new = night.publish("web");
    create!(S3Destination {
        name: "garage",
        endpoint: "http://10.213.7.2:3900",
        region: "garage",
        bucket: "backups",
        access_key: "GK123",
        secret_key: "secret",
        path_style: true,
    })
    .await?;
    let mut service = night.wiki.service().await?;
    update!(service {
        backup_enabled: true,
        backup_inherits: false,
        backup_schedule: "daily",
        // Later than the updates begin, and still within their night.
        backup_hour: 6,
    })
    .await?;

    night.job().await?;
    assert_eq!(night.shelf.questions(), 0);
    night.at("16:00");
    app.travel(14.hours().minutes(5));
    night.job().await?;
    assert_eq!(night.shelf.questions(), 0, "it is due now");

    let tonight = async |status: &str| {
        create!(Backup {
            service: &service,
            trigger: "schedule",
            status,
            prefix: format!("rizzy-hub/wiki/{status}"),
            finished_at: laravel::now(),
        })
        .await
    };
    tonight("failed").await?;
    for _ in 0..2 {
        app.travel(15.minutes());
        assert!(night.works().await?.is_none(), "nothing would bring back its data");
    }
    let (state, detail) = night.state("web").await?;
    assert_eq!(state, "available");
    assert!(detail.starts_with("The last backup of this service failed"), "{detail}");

    night.next();
    tonight("succeeded").await?;
    app.travel(15.minutes());
    night.updates().await?;
    assert_eq!(night.wiki.runs("web"), Some(new));

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn a_second_run_in_the_same_night_does_nothing(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    night.publish("web");
    night.updates().await?;
    let (questions, calls) = (night.shelf.questions(), night.wiki.calls().len());

    for _ in 0..3 {
        app.travel(15.minutes());
        assert!(night.works().await?.is_none());
    }

    assert_eq!(night.shelf.questions(), questions);
    assert_eq!(night.wiki.calls().len(), calls);

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn nothing_happens_outside_the_hours_of_the_night(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    night.publish("web");
    for time in ["03:59", "08:00", "12:00"] {
        night.at(time);
        assert!(night.works().await?.is_none(), "{time}");
    }
    assert_eq!(night.shelf.questions(), 0);

    // Another hour in the settings.
    let mut maintenance = Maintenance::current().await?;
    update!(maintenance { updates_hour: 11 }).await?;
    night.at("16:00");
    app.travel(20.hours());
    night.updates().await?;

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn what_somebody_rolled_back_from_is_not_installed_again(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    let first = night.wiki.runs("web").unwrap();
    let good = night.wiki.latest().await?;
    let unwanted = night.publish("web");
    night.updates().await?;
    assert_eq!(night.wiki.runs("web").as_ref(), Some(&unwanted));
    app.travel(8.hours());
    roll_back(&night, &good).await?;
    assert_eq!(night.wiki.runs("web").as_ref(), Some(&first));

    app.travel(16.hours());
    assert!(night.works().await?.is_none());
    assert!(night.row("web").await?.is_held_back());

    // Something newer yet is welcome.
    let newer = night.publish("web");
    night.next();
    night.updates().await?;
    assert_eq!(night.wiki.runs("web"), Some(newer));

    Ok(())
}

/// Returns the Wiki to an earlier deploy.
async fn roll_back(night: &Night, to: &Deployment) -> laravel::Result<()> {
    let back = deploys::start_rollback(&night.wiki.service().await?, to, night.hub()).await?;
    let back = night.wiki.ended(back.expect("nothing else is going on").id).await?;
    assert_eq!(back.status, "succeeded", "{}", log(&back));

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn a_registry_that_is_silent_after_a_rollback_changes_nothing(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    let good = night.wiki.latest().await?;
    night.publish("web");
    night.updates().await?;
    app.travel(8.hours());
    roll_back(&night, &good).await?;
    let first = night.wiki.runs("web");

    night.shelf.is_away(true);
    app.travel(16.hours());
    assert!(night.works().await?.is_none());
    assert_eq!(night.state("web").await?.0, "unknown");

    night.shelf.is_away(false);
    for _ in 0..2 {
        night.next();
        assert!(night.works().await?.is_none());
        assert!(night.row("web").await?.is_held_back());
    }
    assert_eq!(night.wiki.runs("web"), first);

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn going_back_twice_brings_neither_version_again(app: Application) -> laravel::Result<()> {
    // Three versions that can all be returned to.
    let mut settings = Maintenance::current().await?;
    update!(settings { kept_versions: 5 }).await?;
    let night = Night::over_the_wiki(&app).await?;
    let first = night.wiki.latest().await?;
    night.publish("web");
    let second = night.updates().await?;
    let newest = night.publish("web");
    night.next();
    let third = night.updates().await?;
    roll_back(&night, &second).await?;
    roll_back(&night, &first).await?;

    night.next();
    assert!(night.works().await?.is_none());
    assert!(night.row("web").await?.is_held_back());

    // Whoever goes forward again has changed his mind.
    roll_back(&night, &third).await?;
    assert_eq!(night.wiki.runs("web"), Some(newest));
    night.next();
    assert!(night.works().await?.is_none());
    assert_eq!(night.state("web").await?.0, "current");
    let row = night.row("web").await?;
    let rejected = row.rolled_back.expect("the ones he left stay out").0;
    assert!(!rejected.digests.contains(&digest(&night.wiki.runs("web").unwrap())));

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn a_version_somebody_went_back_from_is_not_installed_again(app: Application) -> laravel::Result<()> {
    let night = Night::after(&app, VERSIONED).await?;
    let old = night.wiki.runs("web").unwrap();
    let good = night.wiki.latest().await?;
    night
        .shelf
        .publish(&format!("{}-web:1.27.3", night.wiki.service.app_name), &old);
    night.publish_as("web", "1.27.4");
    night.updates().await?;
    roll_back(&night, &good).await?;

    // Its maker built the same version anew.
    night.publish_as("web", "1.27.4");
    night.next();
    assert!(night.works().await?.is_none());
    assert!(night.row("web").await?.is_held_back());

    let newer = night.publish_as("web", "1.27.5");
    night.next();
    night.updates().await?;
    assert_eq!(night.wiki.runs("web"), Some(newer));

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn an_old_rollback_holds_back_only_what_it_left(app: Application) -> laravel::Result<()> {
    let off = format!("{DB}{WEB}{VOLUMES}").replace("rizzy.update: 'true'", "rizzy.update: 'false'");
    let night = Night::after(&app, &off).await?;
    let good = night.wiki.latest().await?;
    let left = night.publish("web");
    night.at("17:00");
    assert_eq!(night.wiki.deploy().await?.status, "succeeded");
    assert_eq!(night.wiki.runs("web"), Some(left.clone()));
    roll_back(&night, &good).await?;
    let noted = ImageUpdate::query().get().await?;
    let names: Vec<&str> = noted.iter().map(|row| row.compose_service.as_str()).collect();
    assert_eq!(names, ["web"], "its neighbour stayed as it was");

    // A month later somebody switches updates on, without a deploy.
    night.wiki.save_compose("on", &format!("{DB}{WEB}{VOLUMES}")).await?;
    assert_eq!(night.state("web").await?, ("unknown".into(), String::new()));
    night.falls();
    app.travel((24 * 30).hours());
    assert!(night.works().await?.is_none(), "the registry still has the one it left");
    let newer = night.publish("web");
    night.next();
    night.updates().await?;
    assert_eq!(night.wiki.runs("web"), Some(newer));

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn somebody_may_try_a_bad_image_again(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    let bad = night.publish("web");
    night.wiki.put("crashes", &bad);
    night.updates().await?;
    night.wiki.take("crashes");

    let started = image_updates::start(&night.hub(), &night.wiki.service().await?, &["web".into()], false).await?;

    let update = night.wiki.ended(started.expect("it may be tried").id).await?;
    assert_eq!(update.status, "succeeded", "{}", log(&update));
    assert_eq!(night.wiki.runs("web"), Some(bad));
    assert!(night.failed("web").await?.is_empty());

    let again = image_updates::start(&night.hub(), &night.wiki.service().await?, &["web".into()], false).await?;
    assert_eq!(again.unwrap_err(), "web is up to date.");
    let other = image_updates::start(&night.hub(), &night.wiki.service().await?, &["db".into()], false).await?;
    assert_eq!(
        other.unwrap_err(),
        "Nothing was updated: automatic updates are off for it."
    );

    Ok(())
}

/// A container of the machine that no service of the hub owns.
fn foreign(night: &Night, name: &str, image: &str, labels: &str) {
    let containers = Path::new(&night.hub().podman).with_file_name("containers").join(name);
    std::fs::create_dir_all(&containers).unwrap();
    for (file, text) in [
        ("id", format!("{:0>64}", name.len())),
        ("image", image.to_owned()),
        ("reference", "registry.test/other:latest".to_owned()),
        ("state", "running".to_owned()),
        ("restart", "always".to_owned()),
        ("stack", String::new()),
        ("service", String::new()),
        ("ports", String::new()),
        ("mounts", String::new()),
        ("labels", labels.to_owned()),
    ] {
        std::fs::write(containers.join(file), format!("{text}\n")).unwrap();
    }
}

#[laravel::test(app = with_fake_podman)]
async fn containers_the_hub_did_not_start_are_only_looked_at(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    let (old, new) = (hub_ops::hex(32), hub_ops::hex(32));
    night.shelf.publish("other:latest", &old);
    night.shelf.publish("other:latest", &new);
    foreign(&night, "somebodys", &old, ",\"rizzy.update\":\"true\"");
    foreign(&night, "plain", &old, "");

    assert!(night.works().await?.is_none());

    let machines = app::support::machines::Machine::all(&night.hub()).await?;
    let look = image_updates::foreign_on(&machines[0]).await.expect("it was looked at");
    let found: Vec<(&str, &str)> = look
        .containers
        .iter()
        .map(|container| (container.name.as_str(), container.state.as_str()))
        .collect();
    assert_eq!(found, [("somebodys", "available")]);
    let touched: Vec<String> = app::testing::podman_calls(&app)
        .into_iter()
        .filter(|call| call.contains("somebodys") && !call.starts_with("inspect"))
        .collect();
    assert!(touched.is_empty(), "{touched:?}");

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn a_deploy_since_then_forgets_what_was_found(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    night.job().await?;
    assert_eq!(night.state("web").await?.0, "current");
    app.travel(1.hours());
    assert_eq!(night.wiki.deploy().await?.status, "succeeded");

    let (state, detail) = night.state("web").await?;
    assert_eq!((state.as_str(), detail.as_str()), ("unknown", ""));

    Ok(())
}

async fn props(app: &Application, session: &TestResponse, page: &str) -> serde_json::Value {
    let answer = app.get(page).with_cookies_from(session).await;

    serde_json::to_value(&answer.assert_inertia().page().props).unwrap()
}

#[laravel::test(app = with_fake_podman)]
async fn a_person_checks_and_updates_from_the_pages(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    let session = wiki::unlocked(&app).await?;
    let new = night.publish("web");
    let page = format!("/services/{}", night.wiki.service.uuid);

    night.wiki.post(&session, &format!("{page}/image-checks")).await;
    assert_eq!(
        night.wiki.latest().await?.trigger.as_deref(),
        Some("manual"),
        "nothing is installed"
    );
    let shown = props(&app, &session, &page).await;
    assert_eq!(shown["updates"]["web"]["state"], "available");
    let shown = props(&app, &session, "/settings/maintenance").await;
    let row = &shown["containers"][0];
    assert_eq!((&row["name"], &row["state"]), (&"web".into(), &"available".into()));
    assert_eq!(row["service"]["name"], "Wiki");
    assert!(row["server"].is_null() && shown["machines"][0]["name"] == "This machine");
    assert_eq!(shown["running"]["checks"], false);

    app.post(format!("{page}/image-updates"))
        .with_cookies_from(&session)
        .from(&page)
        .form([("services[]", "web")])
        .await
        .assert_redirect_back_without_errors();
    let update = night.wiki.latest().await?;
    assert_eq!(update.trigger.as_deref(), Some("update"));
    assert_eq!(night.wiki.ended(update.id).await?.status, "succeeded");
    assert_eq!(night.wiki.runs("web"), Some(new));

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn asking_about_everything_installs_nothing(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    let session = wiki::unlocked(&app).await?;
    night.publish("web");
    let before = night.wiki.latest().await?.id;

    app.post("/settings/maintenance/image-checks")
        .with_cookies_from(&session)
        .from("/settings/maintenance")
        .await
        .assert_redirect_back_without_errors();
    until(async || {
        let asked = Maintenance::current().await?.updates_checked_at.is_some();
        Ok(asked && !image_updates::is_checking().await)
    })
    .await?;

    assert_eq!(night.state("web").await?.0, "available");
    assert_eq!(night.wiki.latest().await?.id, before);

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn the_migration_can_be_run_again(app: Application) -> laravel::Result<()> {
    let night = Night::over_the_wiki(&app).await?;
    night.job().await?;
    // As a hub had it that knew one digest of a bad image.
    let bad = digest(&hub_ops::hex(32));
    db::table("image_updates")
        .update(values! { failed_digest: bad.as_str() })
        .await?;

    for _ in 0..2 {
        let forgotten = db::table("migrations")
            .filter(col("migration").like("2026_12_28_8000%"))
            .delete()
            .await?;
        assert_eq!(forgotten, 6);
        app.command("migrate --force").await.assert_successful();

        assert_eq!(night.row("web").await?.state, "current");
        assert_eq!(night.failed("web").await?, [bad.as_str()]);
    }

    Ok(())
}
