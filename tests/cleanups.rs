//! What the hub deletes by itself at night, and everything it leaves alone.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use app::config::hub::Hub;
use app::models::{Deployment, Maintenance, Service};
use app::support::deploys::{self, Action};
use app::support::{cleanups, nightly, operations, rollbacks};
use app::testing::{podman_calls, with_fake_podman};
use laravel::db::Json;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use serde_json::Value;

mod wiki;

use wiki::{Wiki, until};

macro_rules! set {
    ($($setting:ident: $value:expr),+) => {{
        let mut settings = Maintenance::current().await?;
        update!(settings { $($setting: $value),+ }).await?;
    }};
}

struct Night {
    app: Application,
    wiki: Wiki,
}

impl Night {
    /// Some days after the Wiki went through this many versions, at five past the cleanup's hour.
    async fn after(app: &Application, versions: usize) -> laravel::Result<Self> {
        let podman = app.config().section::<Hub>().podman.clone();
        let wiki = Wiki::on(app, Path::new(&podman)).await?;
        for version in 0..versions {
            wiki.release(&version.to_string()).await?;
        }
        let night = Self { app: app.clone(), wiki };
        night.falls().await?;

        Ok(night)
    }

    fn hub(&self) -> Hub {
        self.wiki.hub()
    }

    async fn falls(&self) -> laravel::Result<()> {
        let hour = Maintenance::current().await?.cleanup_hour;
        let window = nightly::window(hour, &laravel::now(), &self.hub().timezone()).unwrap();
        self.app.travel_to(window.start + (24 * 3).hours().minutes(5));

        Ok(())
    }

    fn folder(&self) -> PathBuf {
        Path::new(&self.hub().podman).parent().unwrap().to_owned()
    }

    /// Runs the job and answers with what it told the engine to change.
    async fn job(&self) -> laravel::Result<Vec<String>> {
        let before = podman_calls(&self.app).len();
        let of_wiki = self.wiki.calls().len();
        Box::pin(cleanups::run_due(&self.hub())).await?;
        let mut calls = podman_calls(&self.app).split_off(before);
        calls.extend(self.wiki.calls().split_off(of_wiki));
        for call in &calls {
            assert!(!call.contains("prune"), "{call}");
            let is_image_or_volume = call.starts_with("rmi") || call.starts_with("volume rm");
            assert!(!is_image_or_volume || !call.contains("--force"), "{call}");
            assert!(!call.contains("-data"), "a volume with data: {call}");
        }

        Ok(calls
            .into_iter()
            .filter(|call| {
                [
                    "rmi",
                    "rm",
                    "volume rm",
                    "rename",
                    "stop",
                    "start",
                    "create",
                    "run",
                    "update",
                ]
                .iter()
                .any(|verb| call.starts_with(&format!("{verb} ")))
            })
            .collect())
    }

    async fn report(&self) -> laravel::Result<Value> {
        let report = Maintenance::current().await?.cleanup_report;

        Ok(report.map(|Json(report)| report).expect("it cleaned up"))
    }

    /// Puts a container of the Wiki on the machine, made this many hours ago.
    fn container(&self, name: &str, stack: &str, hours: i64, labels: &str) -> String {
        let id = hub_ops::hex(32);
        let folder = self.folder().join("containers").join(name);
        std::fs::create_dir_all(&folder).unwrap();
        let created = (laravel::now().timestamp() - hours.hours()).to_string();
        for (file, text) in [
            ("id", id.as_str()),
            ("image", &hub_ops::hex(32)),
            ("reference", "registry.test/x:1"),
            ("state", "created"),
            ("restart", "no"),
            ("stack", stack),
            ("service", if stack.is_empty() { "" } else { "web" }),
            ("ports", ""),
            ("mounts", ""),
            ("created", &created),
            ("labels", labels),
        ] {
            std::fs::write(folder.join(file), format!("{text}\n")).unwrap();
        }

        id
    }

    fn has(&self, container: &str) -> bool {
        self.folder().join("containers").join(container).exists()
    }

    /// Puts an image without a name on the machine.
    fn untagged(&self, days: i64) -> String {
        let id = hub_ops::hex(32);
        let folder = self.folder().join("images").join(&id);
        std::fs::create_dir_all(&folder).unwrap();
        let created = (laravel::now().timestamp() - (days * 24).hours()).to_string();
        std::fs::write(folder.join("created"), created).unwrap();

        id
    }

    fn volume(&self, name: &str, hours: i64, labels: &str) {
        let folder = self.folder().join("volumes");
        std::fs::create_dir_all(&folder).unwrap();
        let created = laravel::now().timestamp() - hours.hours();
        let stack = &self.wiki.service.app_name;
        std::fs::write(folder.join(name), format!("{stack} {created} {labels}\n")).unwrap();
    }

    /// Something in the hub's data directory, last touched this many hours ago.
    fn left(&self, path: &str, hours: i64) -> PathBuf {
        let path = self.hub().data_dir().join(path);
        let touched = laravel::now().timestamp() - hours.hours();
        let touched = SystemTime::UNIX_EPOCH + Duration::from_secs(touched.as_second().unsigned_abs());
        let is_file = path.extension().is_some();
        let file = if is_file { path.clone() } else { path.join("inside.txt") };
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "x").unwrap();
        std::fs::File::open(&file).unwrap().set_modified(touched).unwrap();
        if !is_file {
            std::fs::File::open(&path).unwrap().set_modified(touched).unwrap();
        }

        path
    }

    async fn operation(&self, status: &str) -> laravel::Result<Deployment> {
        create!(Deployment {
            service: &self.wiki.service,
            action: "deploy",
            trigger: "manual",
            status,
            runner: operations::runner(),
            heartbeat_at: laravel::now(),
            changed: Some(false),
        })
        .await
    }
}

fn removed_images(calls: &[String]) -> Vec<&str> {
    calls.iter().filter_map(|call| call.strip_prefix("rmi ")).collect()
}

#[laravel::test(app = with_fake_podman)]
async fn versions_beyond_those_to_keep_go_by_their_id(app: Application) -> laravel::Result<()> {
    // Kept so far, because the settings said so.
    set!(kept_versions: 5);
    let night = Night::after(&app, 5).await?;
    let good: Vec<Deployment> = Deployment::query().order_by(Deployment::id.asc()).get().await?;
    let web = |deployment: &Deployment| deployment.images.as_ref().unwrap().0["web"].clone();
    assert_eq!(night.job().await?, [] as [String; 0], "five are kept");
    set!(kept_versions: 2);
    app.travel(24.hours());

    let calls = night.job().await?;

    let mut gone: Vec<String> = good[..3].iter().map(web).collect();
    gone.sort();
    assert_eq!(removed_images(&calls), gone, "{calls:#?}");
    let machine = &night.report().await?["machines"][0];
    assert_eq!((&machine["images"], &machine["freed"]), (&3.into(), &3_000_000.into()));
    let service = night.wiki.service().await?;
    assert_eq!(rollbacks::refusal(&night.hub(), &service, &good[3]).await?, None);
    let too_old = Deployment::find_or_fail(good[2].id).await?;
    assert!(rollbacks::refusal(&night.hub(), &service, &too_old).await?.is_some());

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn what_failed_deploys_fetched_goes(app: Application) -> laravel::Result<()> {
    let night = Night::after(&app, 1).await?;
    let runs = night.wiki.runs("web").unwrap();
    // One that comes up and dies, and one that is there when the next pull is refused.
    let broken = night.wiki.save("broken").await?;
    night.wiki.put("crashes", &broken);
    assert_eq!(night.wiki.deploy().await?.status, "failed");
    let unused = night.wiki.save("unused").await?;
    night.wiki.put("fail", "^create");
    assert_eq!(night.wiki.deploy().await?.status, "failed");
    night.wiki.take("fail");
    // What was there already is not of these, and neither is what no deploy fetched.
    night.wiki.save("own").await?;
    let present = night.wiki.about("db", "image").unwrap();
    let failed: Vec<Deployment> = Deployment::query()
        .filter(Deployment::status.eq("failed"))
        .get()
        .await?;
    for deployment in &failed {
        assert!(!deployment.fetched_images.as_ref().unwrap().0.contains(&present));
    }

    let calls = night.job().await?;

    let mut gone = [broken.as_str(), unused.as_str()];
    gone.sort_unstable();
    assert_eq!(removed_images(&calls), gone, "{calls:#?}");
    assert_eq!(night.wiki.runs("web"), Some(runs));
    for deployment in failed {
        let deployment = Deployment::find_or_fail(deployment.id).await?;
        assert_eq!(deployment.fetched_images, None, "nobody looks for it again");
    }
    app.travel(24.hours());
    assert_eq!(night.job().await?, [] as [String; 0]);

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn a_cleanup_that_was_cut_off_shows_no_older_result(app: Application) -> laravel::Result<()> {
    let night = Night::after(&app, 1).await?;
    night.job().await?;
    assert!(Maintenance::current().await?.cleanup_report.is_some());
    app.travel(24.hours());
    std::fs::write(night.folder().join("hold"), "^images\n")?;
    let hub = night.hub();
    let job = laravel::task::spawn(async move { Box::pin(cleanups::run_due(&hub)).await });
    until(async || {
        Ok(podman_calls(&app)
            .iter()
            .filter(|call| call.starts_with("images"))
            .count()
            > 1)
    })
    .await?;

    assert!(Maintenance::current().await?.cleanup_report.is_none());

    std::fs::remove_file(night.folder().join("hold"))?;
    job.await??;
    assert!(Maintenance::current().await?.cleanup_report.is_some());

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn it_cleans_once_a_night_and_only_then(app: Application) -> laravel::Result<()> {
    let night = Night::after(&app, 1).await?;
    night.job().await?;
    let first = Maintenance::current().await?.cleaned_at;
    assert!(first.is_some());

    app.travel(15.minutes());
    night.job().await?;
    assert_eq!(Maintenance::current().await?.cleaned_at, first);
    app.travel(12.hours());
    night.job().await?;
    assert_eq!(Maintenance::current().await?.cleaned_at, first, "not by day");
    app.travel(12.hours());
    night.job().await?;
    assert_ne!(Maintenance::current().await?.cleaned_at, first);

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn switched_off_it_does_nothing(app: Application) -> laravel::Result<()> {
    let night = Night::after(&app, 3).await?;
    set!(cleanup_enabled: false, kept_versions: 1);

    assert_eq!(night.job().await?, [] as [String; 0]);
    assert_eq!(Maintenance::current().await?.cleaned_at, None);

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn a_busy_machine_is_waited_for_and_then_skipped(app: Application) -> laravel::Result<()> {
    let night = Night::after(&app, 2).await?;
    set!(kept_versions: 1);
    let mut running = night.operation("running").await?;

    assert_eq!(night.job().await?, [] as [String; 0]);
    assert_eq!(Maintenance::current().await?.cleaned_at, None, "it comes back");

    // The last hour of the night, and still something runs.
    app.travel(3.hours());
    update!(running {
        heartbeat_at: laravel::now()
    })
    .await?;
    assert_eq!(night.job().await?, [] as [String; 0]);
    let report = night.report().await?;
    assert_eq!(
        report["machines"][0]["notes"][0],
        "Skipped: a deploy, restore or removal was running."
    );

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn it_stops_when_a_deploy_begins(app: Application) -> laravel::Result<()> {
    set!(kept_versions: 4);
    let night = Night::after(&app, 4).await?;
    set!(kept_versions: 1);
    night.wiki.put("hold", "^nothing");
    std::fs::write(night.folder().join("hold"), "^rmi\n")?;
    let hub = night.hub();
    let job = laravel::task::spawn(async move { Box::pin(cleanups::run_due(&hub)).await });
    until(async || Ok(podman_calls(&app).iter().any(|call| call.starts_with("rmi ")))).await?;
    night.operation("running").await?;
    std::fs::remove_file(night.folder().join("hold"))?;
    job.await??;

    let removed = podman_calls(&app)
        .iter()
        .filter(|call| call.starts_with("rmi "))
        .count();
    assert_eq!(removed, 1, "the one it was at");
    let machine = &night.report().await?["machines"][0];
    assert_eq!(machine["images"], 1);
    assert_eq!(
        machine["notes"][0],
        "Stopped there: a deploy, restore or removal started."
    );

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn a_silent_machine_is_skipped_with_its_reason(app: Application) -> laravel::Result<()> {
    let night = Night::after(&app, 2).await?;
    set!(kept_versions: 1);
    std::fs::write(night.folder().join("fail"), "^images\n")?;

    assert_eq!(night.job().await?, [] as [String; 0]);

    let note = night.report().await?["machines"][0]["notes"][0].clone();
    assert!(note.as_str().unwrap().starts_with("Skipped: "), "{note}");

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn containers_of_cut_off_deploys_go_after_a_day(app: Application) -> laravel::Result<()> {
    let night = Night::after(&app, 1).await?;
    let stack = night.wiki.service.app_name.clone();
    let old = night.container(&format!("next.{stack}-web"), &stack, 25, "");
    let old_trial = night.container(&format!("try.{stack}-db"), &stack, 25, "");
    night.container(&format!("next.{stack}-db"), &stack, 23, "");
    // Somebody else's, whatever its name.
    night.container("next.other-web", "other", 100, "");

    let mut calls = night.job().await?;

    calls.sort();
    let mut expected = [&old, &old_trial].map(|id| format!("rm --force --volumes {id}"));
    expected.sort();
    assert_eq!(calls, expected);
    assert!(night.has(&format!("next.{stack}-db")), "it is younger than a day");
    assert!(night.has("next.other-web"));
    assert!(night.wiki.runs("web").is_some() && night.wiki.runs("db").is_some());

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn the_version_in_service_gets_its_name_and_is_never_removed(app: Application) -> laravel::Result<()> {
    let night = Night::after(&app, 1).await?;
    let id = night.wiki.about("web", "id").unwrap();
    std::fs::rename(night.wiki.path("web"), night.wiki.path("next.web"))?;
    let long_ago = laravel::now().timestamp() - 48.hours();
    std::fs::write(night.wiki.path("next.web").join("created"), long_ago.to_string())?;

    let calls = night.job().await?;

    let name = format!("{}-web", night.wiki.service.app_name);
    assert_eq!(calls, [format!("rename {id} {name}")]);
    assert_eq!(night.wiki.about("web", "id"), Some(id));

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn what_a_waiting_deploy_holds_stays(app: Application) -> laravel::Result<()> {
    let night = Night::after(&app, 1).await?;
    let stack = night.wiki.service.app_name.clone();
    night.container(&format!("next.{stack}-web"), &stack, 48, "");
    let mut current = rollbacks::current(&night.wiki.service).await?.unwrap();
    // As between a commit and the removal of the old containers.
    let mut held = night.operation("failed").await?;
    update!(held {
        held: Some("{}".to_owned())
    })
    .await?;
    assert_eq!(night.job().await?, [] as [String; 0]);
    assert!(night.has(&format!("next.{stack}-web")));
    current.refresh().await?;

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn helpers_that_outlived_their_work_go(app: Application) -> laravel::Result<()> {
    let night = Night::after(&app, 1).await?;
    let label = ",\"rizzy.helper\":\"wiki-data\"";
    let old = night.container("rizzy-hub-files-0123456789abcdef", "", 13, label);
    let young = "rizzy-hub-volume-0123456789abcdef";
    night.container(young, "", 11, label);
    night.container("somebodys", "", 500, "");
    // Their images were made from a helper, so they have the label too.
    let stack = night.wiki.service.app_name.clone();
    let of_a_service = format!("{stack}-files");
    night.container(&of_a_service, &stack, 500, label);
    night.container("by-hand", "", 500, label);
    night.container("rizzy-hub-files-ab12cd-web", "rizzy-hub-files-ab12cd", 500, label);

    assert_eq!(night.job().await?, [format!("rm --force --volumes {old}")]);
    for kept in [
        young,
        "somebodys",
        &of_a_service,
        "by-hand",
        "rizzy-hub-files-ab12cd-web",
    ] {
        assert!(night.has(kept), "{kept}");
    }

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn a_copy_of_a_repository_goes_and_a_volume_with_data_never(app: Application) -> laravel::Result<()> {
    let night = Night::after(&app, 1).await?;
    let name = format!("{}-source", night.wiki.service.app_name);
    // The Compose file's own volume `source` has the same name.
    night.volume(&name, 100, "");
    assert_eq!(night.job().await?, [] as [String; 0]);

    app.travel(24.hours());
    night.volume(&name, 23, ",\"rizzy.source\":\"true\"");
    assert_eq!(night.job().await?, [] as [String; 0], "it is younger than a day");

    app.travel(24.hours());
    night.volume(&name, 25, ",\"rizzy.source\":\"true\"");
    assert_eq!(night.job().await?, [format!("volume rm {name}")]);
    assert_eq!(night.report().await?["machines"][0]["volumes"], 1);

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn without_leftovers_only_images_go(app: Application) -> laravel::Result<()> {
    let night = Night::after(&app, 3).await?;
    let stack = night.wiki.service.app_name.clone();
    set!(cleanup_leftovers: false, kept_versions: 1);
    night.container(&format!("try.{stack}-web"), &stack, 48, "");
    night.volume(&format!("{stack}-source"), 48, ",\"rizzy.source\":\"true\"");
    let build = night.left("builds/wiki-ab12cd-999", 48);

    let calls = night.job().await?;

    assert_eq!(removed_images(&calls).len(), calls.len(), "{calls:?}");
    assert!(!calls.is_empty());
    assert!(build.exists());

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn untagged_images_go_only_when_that_is_switched_on(app: Application) -> laravel::Result<()> {
    let night = Night::after(&app, 1).await?;
    let old = night.untagged(8);
    let young = night.untagged(6);
    let tagged = night.untagged(80);
    std::fs::write(
        night.folder().join("images").join(&tagged).join("tags"),
        "[\"docker.io/library/alpine:3\"]",
    )?;
    assert_eq!(night.job().await?, [] as [String; 0]);

    set!(cleanup_untagged: true);
    // The same age as before, counted from the next night.
    app.travel(24.hours());
    set!(cleanup_untagged_days: 8);
    let calls = night.job().await?;

    assert_eq!(removed_images(&calls), [old.as_str()], "{young} is too young");

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn an_image_a_rollback_needs_stays_without_its_tag(app: Application) -> laravel::Result<()> {
    let night = Night::after(&app, 2).await?;
    set!(cleanup_untagged: true, cleanup_untagged_days: 1);
    for id in Deployment::query()
        .get()
        .await?
        .into_iter()
        .flat_map(|deployment| deployment.images.unwrap().0.into_values())
    {
        let folder = night.folder().join("images").join(&id);
        std::fs::create_dir_all(&folder)?;
        std::fs::write(folder.join("created"), "2020-01-01T00:00:00Z")?;
    }

    assert_eq!(night.job().await?, [] as [String; 0]);

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn folders_of_ended_operations_go(app: Application) -> laravel::Result<()> {
    let night = Night::after(&app, 1).await?;
    let ended = night.operation("failed").await?.id;
    let uuid = laravel::str::Uuid::new_v4();
    let gone = [
        night.left(&format!("builds/wiki-ab12cd-{ended}"), 25),
        night.left("builds/git-0123456789abcdef", 25),
        night.left("restores/424242", 25),
        night.left("backups/424242", 25),
        night.left("dumps/AbCd1234-wiki-20261220-010203.sql", 25),
        night.left(&format!("uploads/{uuid}.part"), 25),
        night.left(&format!("uploads/{uuid}.json"), 30),
    ];
    let other = laravel::str::Uuid::new_v4();
    let kept = [
        night.left("builds/wiki-ab12cd-424242", 23),
        night.left("builds/mine", 100),
        night.left("restores/notes", 100),
        night.left("ssh/id_ed25519.key", 100),
        // One part arrived an hour ago.
        night.left(&format!("uploads/{other}.part"), 1),
        night.left(&format!("uploads/{other}.json"), 30),
    ];

    night.job().await?;

    for path in gone {
        assert!(!path.exists(), "{}", path.display());
    }
    for path in kept {
        assert!(path.exists(), "{}", path.display());
    }
    assert_eq!(night.report().await?["folders"], 6, "an upload counts once");

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn the_folder_of_a_running_operation_stays(app: Application) -> laravel::Result<()> {
    let night = Night::after(&app, 1).await?;
    let running = night.operation("running").await?;
    let build = night.left(&format!("builds/wiki-ab12cd-{}", running.id), 48);

    assert!(cleanups::run(&night.hub()).await?);

    assert!(build.exists());

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn a_link_in_the_data_directory_is_not_followed(app: Application) -> laravel::Result<()> {
    let night = Night::after(&app, 1).await?;
    let precious = night.left("ssh/keys", 48);
    night.left("builds/wiki-ab12cd-424242", 48);
    let link = night.hub().data_dir().join("builds/wiki-ab12cd-424243");
    std::os::unix::fs::symlink(&precious, &link)?;

    // The link itself is from now, so not even it goes.
    app.travel_back();
    app.travel(72.hours());
    cleanups::run(&night.hub()).await?;

    assert!(precious.join("inside.txt").exists());
    assert!(link.symlink_metadata().is_err());

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn two_cleanups_never_run_at_once(app: Application) -> laravel::Result<()> {
    let night = Night::after(&app, 1).await?;
    std::fs::write(night.folder().join("hold"), "^images\n")?;
    let hub = night.hub();
    let first = laravel::task::spawn(async move { cleanups::run(&hub).await });
    until(async || Ok(cleanups::is_running().await)).await?;

    assert!(!cleanups::run(&night.hub()).await?);

    std::fs::remove_file(night.folder().join("hold"))?;
    assert!(first.await??);
    assert!(!cleanups::is_running().await);

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn a_deploy_keeps_as_many_versions_as_the_settings_say(app: Application) -> laravel::Result<()> {
    set!(kept_versions: 3);
    let night = Night::after(&app, 4).await?;
    let good: Vec<Deployment> = Deployment::query().order_by(Deployment::id.asc()).get().await?;
    let service: Service = night.wiki.service().await?;
    assert_eq!(rollbacks::refusal(&night.hub(), &service, &good[1]).await?, None);
    assert!(rollbacks::refusal(&night.hub(), &service, &good[0]).await?.is_some());

    set!(kept_versions: 1);
    let last = deploys::start(&service, Action::Deploy, night.hub()).await?;
    night.wiki.ended(last.id).await?;
    until(async || {
        let row = Deployment::find_or_fail(good[2].id).await?;
        Ok(row.images_gone)
    })
    .await?;

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn the_settings_are_kept_card_by_card(app: Application) -> laravel::Result<()> {
    let session = wiki::unlocked(&app).await?;
    let page = "/settings/maintenance";
    let put = async |fields: &[(&'static str, &'static str)]| {
        app.put(page)
            .with_cookies_from(&session)
            .from(page)
            .form(fields.to_vec())
            .await
    };

    put(&[
        ("cleanup_enabled", "0"),
        ("kept_versions", "4"),
        ("cleanup_untagged", "1"),
    ])
    .await
    .assert_redirect_back_without_errors();
    put(&[("updates_hour", "1")])
        .await
        .assert_redirect_back_without_errors();

    let settings = Maintenance::current().await?;
    assert!(!settings.cleanup_enabled && settings.cleanup_untagged && settings.cleanup_leftovers);
    assert_eq!((settings.kept_versions, settings.updates_hour), (4, 1));
    // Without a version to go back to, or a night that has such an hour, there is nothing to keep.
    for (field, value) in [
        ("kept_versions", "0"),
        ("kept_versions", "11"),
        ("cleanup_untagged_days", "0"),
        ("cleanup_hour", "24"),
        ("updates_hour", "-1"),
    ] {
        put(&[(field, value)]).await.assert_redirect_back_with_errors(&[field]);
    }

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn a_cleanup_can_be_asked_for_by_day(app: Application) -> laravel::Result<()> {
    let night = Night::after(&app, 2).await?;
    set!(cleanup_enabled: false, kept_versions: 1);
    app.travel(8.hours());
    let session = wiki::unlocked(&app).await?;

    app.post("/settings/maintenance/cleanups")
        .with_cookies_from(&session)
        .from("/settings/maintenance")
        .await
        .assert_redirect_back_without_errors();
    until(async || Ok(Maintenance::current().await?.cleanup_report.is_some())).await?;

    let report = night.report().await?;
    assert_eq!(report["machines"][0]["images"], 1, "{report}");

    Ok(())
}
