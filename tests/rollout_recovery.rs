//! Deploys that lose the hub or their machine on the way, against a stand-in for `podman`.

use app::models::{
    Backup, BackupCopy, Deployment, ImageChange, ImageUpdate, Notification, S3Destination, Server, Service,
};
use app::support::deploys::{self, Action, Cancellation};
use app::support::rollouts::{self, Phase};
use app::support::{operations, restores, rollbacks, rollout_recovery};
use laravel::http::client;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use serde_json::json;

mod fake_ssh;
mod wiki;

use fake_ssh::FakeServer;
use wiki::{Wiki, hub, unlocked, until};

/// A database that keeps data, and a web server with a port and an icon that is read from it.
const SERVICES: &str = "  db:\n    image: APP-db:1\n    volumes: ['data:/d']\n  web:\n    image: APP-web:latest\n    ports: ['8080:80']\n    labels: {rizzy.icon: 'container:/icon.png'}\nvolumes: {data: {}}\n";

async fn installed(app: &Application) -> laravel::Result<Wiki> {
    let wiki = Wiki::new(app).await?;
    wiki.image("web");
    wiki.save_compose("one", SERVICES).await?;
    let first = wiki.deploy().await?;
    assert_eq!(first.status, "succeeded", "{:?}", first.log);

    Ok(wiki)
}

fn log(deployment: &Deployment) -> &str {
    deployment.log.as_deref().unwrap_or_default()
}

/// What the stand-in has of the service's containers.
fn standing(wiki: &Wiki) -> Vec<[Option<String>; 4]> {
    let about = |service| ["id", "image", "state", "restart"].map(|what| wiki.about(service, what));
    ["db", "web"].map(about).to_vec()
}

/// The process on this row is gone, as after a restart.
async fn abandoned_by_its_hub(id: u64) -> laravel::Result<()> {
    let row = Deployment::query().filter(Deployment::id.eq(id));
    update!(row {
        runner: Some("web-of-before/1"),
        heartbeat_at: Some(laravel::now().timestamp() - 10.minutes()),
    })
    .await?;

    Ok(())
}

/// How a hub dies in the middle of a command.
#[derive(Clone, Copy, PartialEq)]
enum Command {
    StillHappens,
    NeverHappens,
}

/// Starts this operation and takes its hub away once it gives the first command that begins with
/// `at`, where `APP` is the service's name.
async fn cut_off(wiki: &Wiki, to: Option<&Deployment>, at: &str, command: Command) -> laravel::Result<Deployment> {
    cut_off_after(wiki, to, at, command, async |_| Ok(())).await
}

/// The same, with something that happens during that command, before the hub is gone.
async fn cut_off_after(
    wiki: &Wiki,
    to: Option<&Deployment>,
    at: &str,
    command: Command,
    meanwhile: impl AsyncFnOnce(Deployment) -> laravel::Result<()>,
) -> laravel::Result<Deployment> {
    let at = at.replace("APP", &wiki.service.app_name);
    let queued = create!(Deployment {
        service: &wiki.service,
        action: "deploy",
        trigger: if to.is_some() { "rollback" } else { "manual" },
        status: "queued",
        runner: operations::runner(),
        heartbeat_at: laravel::now(),
        changed: Some(false),
        restores_id: to.map(|to| to.id),
    })
    .await?;
    let before = wiki.calls().len();
    wiki.put("hold", &format!("^{at}"));
    let running = laravel::task::spawn(deploys::running(queued.id, Action::Deploy, wiki.hub()));
    until(async || Ok(wiki.calls()[before..].iter().any(|call| call.starts_with(&at)))).await?;
    meanwhile(Deployment::find_or_fail(queued.id).await?).await?;
    abandoned_by_its_hub(queued.id).await?;
    if command == Command::NeverHappens {
        wiki.put("fail", &format!("^{at}"));
    }
    wiki.take("hold");
    running.await??;
    if command == Command::NeverHappens {
        wiki.take("fail");
    }

    Deployment::find_or_fail(queued.id).await
}

/// What the web server does every minute, until it is through with this deployment.
async fn tended(app: &Application, wiki: &Wiki, id: u64) -> laravel::Result<Deployment> {
    app.tick("cut-off-rollouts").await?;
    let deployment = wiki.ended(id).await?;
    until(async || {
        let row = Deployment::find_or_fail(id).await?;
        Ok(row.status != "succeeded" || row.runner.is_none())
    })
    .await?;

    Ok(deployment)
}

/// The same while the machine is silent: until it let go again.
async fn tried(app: &Application, id: u64) -> laravel::Result<Deployment> {
    let before = Deployment::find_or_fail(id).await?.heartbeat_at;
    app.travel(61.seconds());
    app.tick("cut-off-rollouts").await?;
    until(async || {
        let row = Deployment::find_or_fail(id).await?;
        Ok(row.runner.is_none() && row.heartbeat_at != before)
    })
    .await?;

    Deployment::find_or_fail(id).await
}

fn phase(deployment: &Deployment) -> Phase {
    rollouts::held(deployment).expect("it holds something").phase
}

#[laravel::test(app = crate::hub)]
async fn a_deploy_cut_off_before_its_commit_is_undone(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let good = wiki.latest().await?;
    let old = standing(&wiki);

    for (at, expected, says) in [
        (
            "create --name next.APP-db",
            Phase::Prepare,
            "what ran before still runs.",
        ),
        (
            "create --name next.APP-web",
            Phase::Prepare,
            "what ran before still runs.",
        ),
        ("stop", Phase::Switch, "The version before it runs again."),
        (
            "update --restart no",
            Phase::Switch,
            "The version before it runs again.",
        ),
        ("start next.APP-db", Phase::Switch, "The version before it runs again."),
        ("start next.APP-web", Phase::Switch, "The version before it runs again."),
    ] {
        for command in [Command::StillHappens, Command::NeverHappens] {
            wiki.image("db");
            wiki.image("web");
            let cut = cut_off(&wiki, None, at, command).await?;
            assert_eq!(phase(&cut), expected, "{at}");

            // Nobody else ends it, in any process.
            deploys::recover().await?;
            assert!(!deploys::give_up(Deployment::find_or_fail(cut.id).await?).await?);
            assert!(deploys::busy(&wiki.service().await?).await?);

            let ended = tended(&app, &wiki, cut.id).await?;
            let log = log(&ended);
            assert_eq!(ended.status, "failed", "{at}: {log}");
            assert!(log.contains("The hub restarted before this finished."), "{at}: {log}");
            assert!(log.trim_end().ends_with(says), "{at}: {log}");
            assert!(ended.held.is_none() && ended.changed == Some(false));
            assert_eq!(standing(&wiki), old, "{at}: {log}");
            assert_eq!(wiki.containers(), ["db", "web"], "{at}");
            let service = wiki.service().await?;
            assert_eq!(service.status, "running");
            assert!(!deploys::busy(&service).await?);
            let current = rollbacks::current(&service).await?;
            assert_eq!(current.map(|current| current.id), Some(good.id));
        }
    }

    Ok(())
}

/// The longest moment of a deploy: the new container is started and not healthy yet.
#[laravel::test(app = crate::hub)]
async fn a_deploy_cut_off_in_a_health_wait_is_undone(app: Application) -> laravel::Result<()> {
    let check = "    healthcheck: {test: [CMD, 'true']}\n";
    let beside = format!("  web:\n    image: APP-web:latest\n{check}");
    let instead = format!("{beside}    volumes: ['data:/d']\nvolumes: {{data: {{}}}}\n");
    for (compose, serves) in [(&beside, true), (&instead, false)] {
        let wiki = Wiki::new(&app).await?;
        wiki.image("web");
        wiki.save_compose("one", compose).await?;
        assert_eq!(wiki.deploy().await?.status, "succeeded");
        let old = standing(&wiki);
        let slow = wiki.image("web");
        wiki.put("slow", &slow);
        let started = deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub()).await?;
        wiki.until_said(started.id, "▸ web: waiting to be healthy").await?;

        abandoned_by_its_hub(started.id).await?;
        // Its runner has to see that by itself, though what it waits for never comes.
        let asked = || wiki.calls().iter().filter(|call| call.contains("inspect")).count();
        until(async || {
            let before = asked();
            laravel::task::sleep(std::time::Duration::from_millis(1500)).await;
            Ok(asked() == before)
        })
        .await?;
        let cut = Deployment::find_or_fail(started.id).await?;
        assert_eq!(cut.status, "running");
        assert_eq!(phase(&cut), Phase::Switch);
        assert_eq!(wiki.runs("web").is_some(), serves);
        assert_eq!(wiki.runs("next.web"), Some(slow), "it touched nothing more");

        let ended = tended(&app, &wiki, cut.id).await?;

        assert_eq!(ended.status, "failed", "{}", log(&ended));
        assert!(log(&ended).contains("The hub restarted before this finished."));
        assert_eq!(standing(&wiki), old, "{}", log(&ended));
        assert_eq!(wiki.containers(), ["web"]);
        assert_eq!(wiki.service().await?.status, "running");
    }

    Ok(())
}

/// Podman keeps a container as "stopping", with its process at work, when the `stop` is killed.
fn never_stopped(wiki: &Wiki, service: &str) {
    std::fs::write(wiki.path(service).join("state"), "stopping\n").unwrap();
}

#[laravel::test(app = crate::hub)]
async fn an_old_container_whose_stop_was_cut_off_runs_again(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let old = standing(&wiki);
    wiki.image("db");
    let cut = cut_off(&wiki, None, "stop APP-db", Command::NeverHappens).await?;
    never_stopped(&wiki, "db");

    let ended = tended(&app, &wiki, cut.id).await?;

    assert_eq!(ended.status, "failed");
    assert!(
        log(&ended).trim_end().ends_with("The version before it runs again."),
        "{}",
        log(&ended)
    );
    assert_eq!(standing(&wiki), old);
    assert_eq!(wiki.service().await?.status, "running");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_container_that_never_stopped_is_stopped_before_the_new_one_starts(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    wiki.image("db");
    never_stopped(&wiki, "db");
    let before = wiki.calls().len();

    let deployment = wiki.deploy().await?;

    assert_eq!(deployment.status, "succeeded", "{}", log(&deployment));
    let calls = wiki.calls().split_off(before);
    let place = |call: &str| {
        let call = call.replace("APP", &wiki.service.app_name);
        calls.iter().position(|made| *made == call)
    };
    let (stop, start) = (place("stop APP-db"), place("start next.APP-db"));
    assert!(stop.is_some() && stop < start, "{calls:#?}");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_commit_goes_on_wherever_it_was_cut(app: Application) -> laravel::Result<()> {
    for (at, command) in [
        // Before the first old container goes, between it and the name, between two services, and
        // before and after the last container that has to go.
        ("rm --force --volumes APP-db", Command::NeverHappens),
        ("rm --force --volumes APP-db", Command::StillHappens),
        ("rename", Command::NeverHappens),
        ("rename", Command::StillHappens),
        ("rm --force --volumes APP-web", Command::NeverHappens),
        ("rm --force --volumes APP-web", Command::StillHappens),
        ("rm --force --volumes APP-gone", Command::NeverHappens),
        ("rm --force --volumes APP-gone", Command::StillHappens),
    ] {
        let wiki = Wiki::new(&app).await?;
        let with_another = SERVICES.replace("volumes: {data", "  gone:\n    image: APP-gone:1\nvolumes: {data");
        wiki.image("web");
        wiki.save_compose("one", &with_another).await?;
        assert_eq!(wiki.deploy().await?.status, "succeeded");
        let (db, web) = (wiki.image("db"), wiki.image("web"));
        wiki.save_compose("two", SERVICES).await?;
        let cut = cut_off(&wiki, None, at, command).await?;
        assert_eq!(phase(&cut), Phase::Commit, "{at}");
        let before = wiki.calls().len();

        let ended = tended(&app, &wiki, cut.id).await?;

        assert_eq!(ended.status, "succeeded", "{at}: {}", log(&ended));
        assert!(ended.held.is_none());
        assert_eq!(wiki.containers(), ["db", "web"], "{at}");
        assert_eq!((wiki.runs("db"), wiki.runs("web")), (Some(db), Some(web)), "{at}");
        assert_eq!(wiki.about("web", "restart").as_deref(), Some("always"));
        let service = wiki.service().await?;
        assert_eq!(service.status, "running");
        let current = rollbacks::current(&service).await?;
        assert_eq!(current.map(|current| current.id), Some(cut.id));
        let calls = wiki.calls().split_off(before);
        assert!(
            calls.iter().any(|call| call.contains(":/icon.png")),
            "what follows a deploy is done too: {calls:#?}"
        );
        wiki.removed().await?;
    }

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_commit_never_ends_with_a_new_container_that_is_down(app: Application) -> laravel::Result<()> {
    let without_port = SERVICES.replace("    ports: ['8080:80']\n", "");
    for (compose, said) in [
        // The old web server had to stop, or ran on beside the new one.
        (SERVICES, "The old web runs again. Deploy it again."),
        (&without_port, "The old web still runs. Deploy it again."),
    ] {
        for falls in [true, false] {
            let wiki = Wiki::new(&app).await?;
            wiki.image("web");
            wiki.save_compose("one", compose).await?;
            assert_eq!(wiki.deploy().await?.status, "succeeded");
            let old = standing(&wiki);
            let web = wiki.image("web");
            let cut = cut_off(&wiki, None, "rm --force --volumes APP-web", Command::NeverHappens).await?;
            assert_eq!(phase(&cut), Phase::Commit);
            std::fs::write(wiki.path("next.web").join("state"), "exited\n")?;
            if falls {
                wiki.put("crashes", &web);
            }

            let ended = tended(&app, &wiki, cut.id).await?;

            assert!(
                log(&ended).contains("▸ Start web again, which is down"),
                "{}",
                log(&ended)
            );
            assert_eq!(wiki.containers(), ["db", "web"]);
            let service = wiki.service().await?;
            if falls {
                assert_eq!(ended.status, "failed", "{}", log(&ended));
                assert!(
                    log(&ended)
                        .contains("✗ web went down after it was proven and doesn't stay up: it exited with code 2"),
                    "{}",
                    log(&ended)
                );
                assert!(log(&ended).trim_end().ends_with(said), "{}", log(&ended));
                assert_eq!(standing(&wiki), old);
                assert_eq!(service.status, "failed");
            } else {
                assert_eq!(ended.status, "succeeded", "{}", log(&ended));
                assert_eq!(wiki.runs("web"), Some(web));
                assert_eq!(service.status, "running");
            }
            wiki.removed().await?;
        }
    }

    // One that runs and is unwell is no better.
    let checked = SERVICES.replace("ports:", "healthcheck: {test: x}\n    ports:");
    let without_port = checked.replace("    ports: ['8080:80']\n", "");
    for (compose, said) in [
        (&checked, "The old web runs again. Deploy it again."),
        (&without_port, "The old web still runs. Deploy it again."),
    ] {
        let wiki = Wiki::new(&app).await?;
        wiki.image("web");
        wiki.save_compose("one", compose).await?;
        assert_eq!(wiki.deploy().await?.status, "succeeded");
        let old = standing(&wiki);
        let web = wiki.image("web");
        let cut = cut_off(&wiki, None, "rm --force --volumes APP-web", Command::NeverHappens).await?;
        assert_eq!(phase(&cut), Phase::Commit);
        wiki.put("sick", &web);

        let ended = tended(&app, &wiki, cut.id).await?;

        assert_eq!(ended.status, "failed", "{}", log(&ended));
        assert!(
            log(&ended).contains("✗ web turned unhealthy after it was proven."),
            "{}",
            log(&ended)
        );
        assert!(log(&ended).trim_end().ends_with(said), "{}", log(&ended));
        assert_eq!(standing(&wiki), old);
        assert_eq!(wiki.containers(), ["db", "web"]);
        wiki.removed().await?;
    }

    // On a first deploy there is nothing to go back to, and still it is no success.
    let wiki = Wiki::new(&app).await?;
    let web = wiki.image("web");
    wiki.save_compose("one", SERVICES).await?;
    let cut = cut_off(&wiki, None, "rename", Command::NeverHappens).await?;
    std::fs::write(wiki.path("next.web").join("state"), "exited\n")?;
    wiki.put("crashes", &web);
    let ended = tended(&app, &wiki, cut.id).await?;
    assert_eq!(ended.status, "failed", "{}", log(&ended));
    assert_eq!(wiki.containers(), ["db", "web"]);
    assert_eq!(wiki.service().await?.status, "failed");

    Ok(())
}

/// A hub that watches for longer than one look.
fn watchful() -> Application {
    wiki::configured().with_env("HUB_DEPLOY_WATCH_SECONDS", "1").create()
}

#[laravel::test(app = crate::watchful)]
async fn a_commit_never_ends_with_a_new_container_that_keeps_failing(app: Application) -> laravel::Result<()> {
    let without_port = SERVICES.replace("    ports: ['8080:80']\n", "");
    for (compose, said) in [
        (SERVICES, "The old web runs again. Deploy it again."),
        (&without_port, "The old web still runs. Deploy it again."),
    ] {
        let wiki = Wiki::new(&app).await?;
        wiki.image("web");
        wiki.save_compose("one", compose).await?;
        assert_eq!(wiki.deploy().await?.status, "succeeded");
        let old = standing(&wiki);
        let web = wiki.image("web");
        let cut = cut_off(&wiki, None, "rm --force --volumes APP-web", Command::NeverHappens).await?;
        assert_eq!(phase(&cut), Phase::Commit);
        // It runs at every look, and failed before each.
        wiki.put("loops", &web);

        let ended = tended(&app, &wiki, cut.id).await?;

        assert_eq!(ended.status, "failed", "{}", log(&ended));
        assert!(
            log(&ended).contains("✗ web went down after it was proven and doesn't stay up: it was started again"),
            "{}",
            log(&ended)
        );
        assert!(!log(&ended).contains("which is down"), "{}", log(&ended));
        assert!(log(&ended).trim_end().ends_with(said), "{}", log(&ended));
        assert_eq!(standing(&wiki), old);
        assert_eq!(wiki.containers(), ["db", "web"]);
        assert_eq!(wiki.service().await?.status, "failed");
    }

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_commit_never_ends_with_a_server_that_ended_well(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    wiki.image("web");
    let on_failure = SERVICES.replace("ports:", "restart: on-failure\n    ports:");
    wiki.save_compose("one", &on_failure).await?;
    assert_eq!(wiki.deploy().await?.status, "succeeded");
    let old = standing(&wiki);
    let web = wiki.image("web");
    let cut = cut_off(&wiki, None, "rm --force --volumes APP-web", Command::NeverHappens).await?;
    std::fs::write(wiki.path("next.web").join("state"), "stopped\n")?;
    wiki.put("ends", &web);

    let ended = tended(&app, &wiki, cut.id).await?;

    assert_eq!(ended.status, "failed", "{}", log(&ended));
    assert!(
        log(&ended).contains("ended by itself, and it publishes a port, so it should keep running."),
        "{}",
        log(&ended)
    );
    assert!(
        log(&ended)
            .trim_end()
            .ends_with("The old web runs again. Deploy it again."),
        "{}",
        log(&ended)
    );
    assert_eq!(standing(&wiki), old);

    Ok(())
}

#[laravel::test(app = crate::on_an_old_podman)]
async fn an_old_container_that_came_back_stops_before_the_new_one_starts_again(
    app: Application,
) -> laravel::Result<()> {
    for falls in [false, true] {
        let wiki = Wiki::on(&app, &wiki::old_podman()).await?;
        wiki.image("web");
        wiki.save_compose("one", SERVICES).await?;
        assert_eq!(wiki.deploy().await?.status, "succeeded");
        let old = standing(&wiki);
        let db = wiki.image("db");
        let cut = cut_off(&wiki, None, "rm --force --volumes APP-db", Command::NeverHappens).await?;
        assert_eq!(phase(&cut), Phase::Commit);
        // Its machine restarted, and the old one was faster.
        std::fs::write(wiki.path("next.db").join("state"), "exited\n")?;
        std::fs::write(wiki.path("db").join("state"), "running\n")?;
        let new = wiki.about("next.db", "id").expect("it was made");
        if falls {
            wiki.put("crashes", &db);
        }
        let before = wiki.calls().len();

        let ended = tended(&app, &wiki, cut.id).await?;

        let calls = wiki.calls().split_off(before);
        let place = |call: String| calls.iter().position(|made| *made == call);
        let stop = place(format!("stop {}-db", wiki.service.app_name));
        assert!(stop.is_some() && stop < place(format!("start {new}")), "{calls:#?}");
        assert_eq!(wiki.containers(), ["db", "web"]);
        if falls {
            assert_eq!(ended.status, "failed", "{}", log(&ended));
            assert_eq!(standing(&wiki), old);
        } else {
            assert_eq!(ended.status, "succeeded", "{}", log(&ended));
            assert_eq!(wiki.runs("db"), Some(db));
        }
        wiki.removed().await?;
    }

    Ok(())
}

fn on_an_old_podman() -> Application {
    app::testing::configure()
        .with_env("HUB_PODMAN", wiki::old_podman().to_string_lossy())
        .create()
}

#[laravel::test(app = crate::on_an_old_podman)]
async fn an_old_podman_is_waited_for_while_a_new_container_can_start_by_itself(
    app: Application,
) -> laravel::Result<()> {
    let wiki = Wiki::on(&app, &wiki::old_podman()).await?;
    wiki.image("web");
    wiki.save_compose("one", SERVICES).await?;
    assert_eq!(wiki.deploy().await?.status, "succeeded");
    let old = standing(&wiki);
    wiki.image("db");
    let cut = cut_off(&wiki, None, "create --name next.APP-db", Command::StillHappens).await?;
    wiki.put("fail", ".");
    tried(&app, cut.id).await?;
    app.travel(1.hours());

    let row = tried(&app, cut.id).await?;

    assert_eq!(row.status, "running", "{}", log(&row));
    assert_eq!(phase(&row), Phase::Prepare);
    until(async || {
        let title = Notification::title.eq("Wiki: a deploy waits for this machine");
        Notification::query().filter(title).exists().await
    })
    .await?;
    wiki.take("fail");
    let ended = tended(&app, &wiki, cut.id).await?;
    assert_eq!(ended.status, "failed");
    assert_eq!(standing(&wiki), old);
    assert_eq!(wiki.containers(), ["db", "web"]);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn what_follows_a_good_deploy_is_caught_up_on_once(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let good = wiki.latest().await?;
    until(async || Ok(Deployment::find_or_fail(good.id).await?.runner.is_none())).await?;
    let asked = || wiki.calls().iter().filter(|call| call.contains(":/icon.png")).count();
    let before = asked();

    app.tick("cut-off-rollouts").await?;
    assert_eq!(asked(), before, "nothing was cut off");
    abandoned_by_its_hub(good.id).await?;
    tended(&app, &wiki, good.id).await?;
    assert_eq!(asked(), before + 1);
    app.tick("cut-off-rollouts").await?;
    assert_eq!(asked(), before + 1);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_rollback_is_finished_with_the_settings_it_went_back_to(app: Application) -> laravel::Result<()> {
    for somebody_saves in [false, true] {
        let wiki = Wiki::new(&app).await?;
        let (good, web) = wiki.release("one").await?;
        wiki.release("two").await?;
        let cut = cut_off(&wiki, Some(&good), "rename", Command::NeverHappens).await?;
        assert_eq!(phase(&cut), Phase::Commit);
        assert!(
            wiki.service().await?.compose.starts_with("# two"),
            "what it goes back to may still fall"
        );
        if somebody_saves {
            let mut service = wiki.service().await?;
            update!(service {
                env: Some("VERSION=his\n")
            })
            .await?;
        }

        let ended = tended(&app, &wiki, cut.id).await?;

        assert_eq!(ended.status, "succeeded", "{}", log(&ended));
        assert_eq!(wiki.runs("web"), Some(web));
        let service = wiki.service().await?;
        let saved = if somebody_saves {
            ("# two", "his")
        } else {
            ("# one", "one")
        };
        assert!(service.compose.starts_with(saved.0), "{}", service.compose);
        assert_eq!(service.variables()["VERSION"], saved.1);
        assert_eq!(
            log(&ended).contains("so those stay saved"),
            somebody_saves,
            "{}",
            log(&ended)
        );
    }

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_silent_machine_is_waited_for_during_the_switch(app: Application) -> laravel::Result<()> {
    waited_for(&app, "start next.APP-web", Command::StillHappens, Phase::Switch).await
}

#[laravel::test(app = crate::hub)]
async fn a_silent_machine_is_waited_for_during_the_commit(app: Application) -> laravel::Result<()> {
    waited_for(
        &app,
        "rm --force --volumes APP-web",
        Command::NeverHappens,
        Phase::Commit,
    )
    .await
}

/// Cuts a deploy off there, keeps its machine silent for more than an hour, and brings it back.
async fn waited_for(app: &Application, at: &str, command: Command, expected: Phase) -> laravel::Result<()> {
    let session = unlocked(app).await?;
    let wiki = installed(app).await?;
    let old = standing(&wiki);
    let web = wiki.image("web");
    let cut = cut_off(&wiki, None, at, command).await?;
    assert_eq!(phase(&cut), expected);
    assert_eq!(wiki.about("next.web", "state").as_deref(), Some("running"), "it serves");
    let told = async || {
        let title = Notification::title.eq("Wiki: a deploy waits for this machine");
        Notification::query()
            .filter(title)
            .filter(Notification::path.eq(format!("/services/{}?tab=deployments", wiki.service.uuid)))
            .count()
            .await
    };

    // Nothing and nobody else takes the only container that serves.
    app.post(format!("/containers/local/next.{}-web/actions", wiki.service.app_name))
        .with_cookies_from(&session)
        .form([("action", "remove")])
        .await
        .assert_redirect();
    deploys::recover().await?;
    assert_eq!(wiki.about("next.web", "state").as_deref(), Some("running"));

    wiki.put("fail", ".");
    for _ in 0..3 {
        let row = tried(app, cut.id).await?;
        assert_eq!(log(&row).matches("does not answer").count(), 1, "{}", log(&row));
    }
    assert_eq!(told().await?, 0, "a few minutes are no news");
    assert!(
        deploys::start_if_free(&wiki.service().await?, Action::Stop, wiki.hub())
            .await?
            .is_none()
    );
    app.get(format!("/services/{}", wiki.service.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("activity.deploying", true)
        .equals(
            "activity.waits_for",
            json!({ "machine": "this machine", "refusal": null }),
        );

    app.travel(1.hours());
    for _ in 0..3 {
        let row = tried(app, cut.id).await?;
        assert_eq!(row.status, "running");
        assert_eq!(phase(&row), expected);
    }
    until(async || Ok(told().await? > 0)).await?;
    assert_eq!(told().await?, 1);

    wiki.take("fail");
    assert_eq!(wiki.about("next.web", "state").as_deref(), Some("running"));
    let ended = tended(app, &wiki, cut.id).await?;
    assert_eq!(wiki.containers(), ["db", "web"]);
    if expected == Phase::Commit {
        assert_eq!(ended.status, "succeeded", "{}", log(&ended));
        assert_eq!(wiki.runs("web"), Some(web));
    } else {
        assert_eq!(ended.status, "failed");
        assert_eq!(standing(&wiki), old);
    }
    assert_eq!(wiki.service().await?.status, "running");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_deploy_that_stopped_nothing_ends_after_an_hour_of_silence(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let old = standing(&wiki);
    wiki.image("web");
    let cut = cut_off(&wiki, None, "create --name next.APP-web", Command::StillHappens).await?;

    wiki.put("fail", ".");
    assert_eq!(tried(&app, cut.id).await?.status, "running");
    app.travel(1.hours());
    app.tick("cut-off-rollouts").await?;
    let ended = wiki.ended(cut.id).await?;

    assert_eq!(ended.status, "failed");
    assert!(
        log(&ended).contains("did not answer for an hour. The next deploy removes"),
        "{}",
        log(&ended)
    );
    assert_eq!(wiki.service().await?.status, "running");
    wiki.take("fail");
    assert_eq!(standing(&wiki), old);
    assert_eq!(wiki.containers(), ["db", "next.web", "web"]);
    assert_eq!(wiki.deploy().await?.status, "succeeded");
    assert_eq!(wiki.containers(), ["db", "web"]);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn containers_that_are_gone_are_skipped_and_named(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    wiki.image("web");
    let cut = cut_off(&wiki, None, "start next.APP-web", Command::StillHappens).await?;
    wiki.forget("web");
    wiki.forget("next.web");

    let ended = tended(&app, &wiki, cut.id).await?;

    assert_eq!(ended.status, "failed");
    assert!(log(&ended).contains("web is gone from the machine."), "{}", log(&ended));
    assert_eq!(wiki.service().await?.status, "failed");
    assert_eq!(
        wiki.deploy().await?.status,
        "succeeded",
        "nothing is taken for unchanged"
    );
    assert_eq!(wiki.containers(), ["db", "web"]);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_deploy_cut_off_before_any_container_leaves_the_service_as_it_was(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let left_as = async |status: &str, says: &str| -> laravel::Result<()> {
        let cut = cut_off(&wiki, None, "pull", Command::NeverHappens).await?;
        assert!(cut.held.is_none());
        deploys::recover().await?;
        let ended = Deployment::find_or_fail(cut.id).await?;
        assert_eq!(ended.status, "failed");
        assert!(log(&ended).trim_end().ends_with(says), "{}", log(&ended));
        assert_eq!(wiki.service().await?.status, status);
        Ok(())
    };

    left_as("running", "what ran before still runs.").await?;
    let stop = deploys::start(&wiki.service().await?, Action::Stop, wiki.hub()).await?;
    assert_eq!(wiki.ended(stop.id).await?.status, "succeeded");
    left_as("stopped", "Deploy it to start them.").await?;
    let mut stop = Deployment::find_or_fail(stop.id).await?;
    update!(stop { status: "failed" }).await?;
    left_as("failed", "No container was touched.").await?;

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_deploy_cut_off_after_many_that_changed_nothing_leaves_the_service_running(
    app: Application,
) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    for _ in 0..11 {
        let unchanged = wiki.deploy().await?;
        assert_eq!(unchanged.changed, Some(false), "{}", log(&unchanged));
    }
    let cut = cut_off(&wiki, None, "pull", Command::NeverHappens).await?;

    deploys::recover().await?;

    let ended = Deployment::find_or_fail(cut.id).await?;
    assert_eq!(ended.status, "failed");
    assert!(log(&ended).contains("what ran before still runs"), "{}", log(&ended));
    assert_eq!(wiki.service().await?.status, "running");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_deploy_after_a_restore_that_is_cut_off_has_failed(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    wiki.forget("web");
    wiki.forget("db");
    create!(Deployment {
        service: &wiki.service,
        action: "restore",
        status: "succeeded",
        changed: Some(true),
        finished_at: laravel::now(),
    })
    .await?;
    let cut = cut_off(&wiki, None, "pull", Command::NeverHappens).await?;

    deploys::recover().await?;

    let ended = Deployment::find_or_fail(cut.id).await?;
    assert_eq!(ended.status, "failed");
    assert!(log(&ended).contains("None of its containers runs"), "{}", log(&ended));
    assert_eq!(wiki.service().await?.status, "failed", "nobody stopped it");

    Ok(())
}

/// Older hubs tried a new version out beside the old one before they switched.
#[laravel::test(app = crate::hub)]
async fn a_trial_of_an_older_hub_is_cleared_away(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let old = standing(&wiki);
    wiki.image("web");
    let cut = cut_off(&wiki, None, "create --name next.APP-web", Command::StillHappens).await?;
    assert_eq!(phase(&cut), Phase::Prepare);
    std::fs::create_dir(wiki.path("try.web"))?;
    for file in std::fs::read_dir(wiki.path("next.web"))? {
        let file = file?;
        std::fs::copy(file.path(), wiki.path("try.web").join(file.file_name()))?;
    }
    std::fs::write(wiki.path("try.web").join("id"), format!("{}\n", hub_ops::hex(32)))?;
    std::fs::write(wiki.path("try.web").join("state"), "running\n")?;
    assert_eq!(wiki.containers(), ["db", "next.web", "try.web", "web"]);

    let ended = tended(&app, &wiki, cut.id).await?;

    assert_eq!(ended.status, "failed", "{}", log(&ended));
    assert!(
        log(&ended).trim_end().ends_with("what ran before still runs."),
        "{}",
        log(&ended)
    );
    assert_eq!(wiki.containers(), ["db", "web"]);
    assert_eq!(standing(&wiki), old);

    Ok(())
}

async fn failures_told() -> laravel::Result<u64> {
    Notification::query()
        .filter(Notification::title.eq("Wiki: deploy failed"))
        .count()
        .await
}

#[laravel::test(app = crate::hub)]
async fn a_cancelled_deploy_that_is_cut_off_ends_as_cancelled(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let old = standing(&wiki);

    for at in ["pull", "create --name next.APP-web", "start next.APP-web"] {
        wiki.image("web");
        let cut = cut_off_after(&wiki, None, at, Command::NeverHappens, async |mut deployment| {
            assert_eq!(deploys::cancel(&mut deployment).await?, Cancellation::Asked);
            Ok(())
        })
        .await?;
        deploys::recover().await?;
        let ended = tended(&app, &wiki, cut.id).await?;

        assert_eq!(ended.status, "cancelled", "{at}: {}", log(&ended));
        assert_eq!(standing(&wiki), old, "{at}");
        assert_eq!(wiki.containers(), ["db", "web"], "{at}");
        assert_eq!(wiki.service().await?.status, "running", "{at}");
    }
    assert_eq!(failures_told().await?, 0);

    // Nobody found out whether the image of an update works, so it may be tried again.
    for is_cancelled in [true, false] {
        let service = wiki.service().await?;
        ImageUpdate::query().delete().await?;
        create!(ImageUpdate {
            service_id: service.id,
            compose_service: "web",
            image: "web:latest",
            state: "available",
        })
        .await?;
        wiki.image("web");
        let change = ImageChange {
            image: "web:latest".into(),
            from: Some("sha256:aa".into()),
            to: "sha256:bb".into(),
            version: None,
        };
        let runs = rollbacks::current(&service).await?.expect("it was deployed").id;
        let update = deploys::claim_update(&service, runs, [("web".to_owned(), change)].into())
            .await?
            .expect("nothing else is going on");
        wiki.put("hold", "^start next");
        let before = wiki.calls().len();
        let running = laravel::task::spawn(deploys::running(update.id, Action::Deploy, wiki.hub()));
        until(async || Ok(wiki.calls()[before..].iter().any(|call| call.starts_with("start next")))).await?;
        let mut row = Deployment::find_or_fail(update.id).await?;
        if is_cancelled {
            assert_eq!(deploys::cancel(&mut row).await?, Cancellation::Asked);
        }
        abandoned_by_its_hub(update.id).await?;
        wiki.take("hold");
        running.await??;
        let ended = tended(&app, &wiki, update.id).await?;

        assert_eq!(ended.status == "cancelled", is_cancelled, "{}", log(&ended));
        let noted = ImageUpdate::query().first().await?.expect("it is watched");
        assert_eq!(
            noted.failed_digests.is_none(),
            is_cancelled,
            "{:?}",
            noted.failed_digests
        );
        assert_eq!(standing(&wiki), old);
    }

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_deploy_cancelled_while_its_machine_is_silent_ends_as_cancelled(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let wiki = installed(&app).await?;
    let old = standing(&wiki);
    wiki.image("web");
    let cut = cut_off(&wiki, None, "start next.APP-web", Command::StillHappens).await?;
    wiki.put("fail", ".");
    tried(&app, cut.id).await?;

    wiki.post(&session, &format!("/deployments/{}/cancels", cut.uuid)).await;
    assert_eq!(
        tried(&app, cut.id).await?.status,
        "running",
        "its machine is still silent"
    );
    wiki.take("fail");
    let ended = tended(&app, &wiki, cut.id).await?;

    assert_eq!(ended.status, "cancelled", "{}", log(&ended));
    assert_eq!(standing(&wiki), old);
    assert_eq!(wiki.service().await?.status, "running");
    assert_eq!(failures_told().await?, 0);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_deploy_in_its_commit_is_past_cancelling(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let wiki = installed(&app).await?;
    let web = wiki.image("web");
    let cut = cut_off(&wiki, None, "rm --force --volumes APP-web", Command::NeverHappens).await?;

    wiki.post(&session, &format!("/deployments/{}/cancels", cut.uuid)).await;

    let row = Deployment::find_or_fail(cut.id).await?;
    assert!(row.cancel_requested_at.is_none());
    app.get(format!("/services/{}?tab=deployments", wiki.service.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("deployments.rows.0.past_cancelling", true)
        .equals("deployments.rows.1.past_cancelling", false);
    let ended = tended(&app, &wiki, cut.id).await?;
    assert_eq!(ended.status, "succeeded", "{}", log(&ended));
    assert_eq!(wiki.runs("web"), Some(web));

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn an_engine_that_refuses_is_not_called_silent(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let waits_for = async || rollout_recovery::waits_for(&wiki.service().await?).await;
    wiki.image("web");
    let cut = cut_off(&wiki, None, "rm --force --volumes APP-web", Command::NeverHappens).await?;
    wiki.put("fail", "^rm --force --volumes .*-web");

    let row = tried(&app, cut.id).await?;
    assert!(log(&row).contains("did not let the hub finish this"), "{}", log(&row));
    let refused = waits_for().await?.expect("it waits");
    assert_eq!(refused.machine, "this machine");
    assert!(
        refused
            .refusal
            .is_some_and(|refusal| refusal.contains("refused by the test"))
    );
    app.travel(1.hours());
    tried(&app, cut.id).await?;
    until(async || {
        let title = Notification::title.eq("Wiki: a deploy can't end, this machine refuses");
        Notification::query().filter(title).exists().await
    })
    .await?;

    wiki.put("fail", ".");
    tried(&app, cut.id).await?;
    let silent = waits_for().await?.expect("it waits");
    assert_eq!(silent.refusal, None);
    wiki.take("fail");
    assert_eq!(tended(&app, &wiki, cut.id).await?.status, "succeeded");
    assert!(waits_for().await?.is_none());

    // One that stopped nothing ends after an hour, and says why.
    wiki.image("web");
    let cut = cut_off(&wiki, None, "create --name next.APP-web", Command::StillHappens).await?;
    wiki.put("fail", "^rm\n^inspect");
    tried(&app, cut.id).await?;
    app.travel(1.hours());
    app.tick("cut-off-rollouts").await?;
    let ended = wiki.ended(cut.id).await?;
    let log = log(&ended);
    assert!(log.contains("did not let the hub undo this for an hour"), "{log}");
    assert!(!log.contains("did not answer"), "{log}");

    Ok(())
}

/// A service in the middle of a switch whose machine has been silent since, with a push behind it.
async fn waiting_for_its_machine(app: &Application, wiki: &Wiki) -> laravel::Result<(Deployment, Deployment)> {
    wiki.image("web");
    let cut = cut_off(wiki, None, "start next.APP-web", Command::StillHappens).await?;
    let push = deploys::start_or_wait(&wiki.service().await?, wiki.hub()).await?;
    assert_eq!(push.status, "waiting");
    assert!(
        !rollout_recovery::abandon(&wiki.service().await?, "Too early.").await?,
        "nobody has asked the machine yet"
    );
    wiki.put("fail", ".");

    Ok((tried(app, cut.id).await?, push))
}

/// An empty tar, gzipped.
const ARCHIVE: &[u8] = b"\x1f\x8b\x08\x00\x00\x00\x00\x00\x02\xff\x63\x60\x18\x05\xa3\x60\x14\x8c\x54\x00\x00\x2e\xaf\xb5\xef\x00\x04\x00\x00";

/// A good backup of the service in a storage at this address.
async fn backed_up(wiki: &Wiki, endpoint: &str) -> laravel::Result<Backup> {
    let garage = create!(S3Destination {
        name: "garage",
        endpoint,
        region: "garage",
        bucket: "backups",
        access_key: "a",
        secret_key: "b",
    })
    .await?;
    let backup = create!(Backup {
        service: &wiki.service,
        prefix: "wiki",
        trigger: "manual",
        status: "succeeded",
        volumes: format!("{}_data", wiki.service.app_name),
    })
    .await?;
    create!(BackupCopy {
        backup: &backup,
        s3_destination_id: garage.id,
        status: "succeeded",
    })
    .await?;

    Ok(backup)
}

/// Nobody answers there.
const DEAD_STORAGE: &str = "http://127.0.0.1:9";
const STORAGE: &str = "http://10.213.7.2:3900";

async fn nas(host: &str) -> laravel::Result<(FakeServer, Server)> {
    let row = create!(Server {
        name: "nas",
        host,
        public_key: "ssh-ed25519 test",
        username: "podman",
    })
    .await?;

    Ok((FakeServer::new(host), row))
}

async fn restored(wiki: &Wiki) -> laravel::Result<Deployment> {
    let restore = async || {
        Deployment::query()
            .filter(Deployment::service_id.eq(wiki.service.id))
            .filter(Deployment::action.eq("restore"))
            .first()
            .await
    };
    let restore = restore().await?.expect("it began");
    wiki.ended(restore.id).await
}

#[laravel::test(app = crate::hub)]
async fn a_restore_elsewhere_that_fails_leaves_the_deploy_to_its_machine(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    for (case, endpoint, body) in [
        ("dead storage", DEAD_STORAGE, ARCHIVE),
        ("broken archive", STORAGE, &ARCHIVE[..20]),
        ("dead machine", STORAGE, ARCHIVE),
        ("failed swap", STORAGE, ARCHIVE),
    ] {
        let _http = client::fake().with("10.213.7.2:3900/*", client::response().body(body));
        let (machine, nas) = nas(&format!("nas-{}.test", case.replace(' ', "-"))).await?;
        if case == "dead machine" {
            machine.goes_down();
        }
        if case == "failed swap" {
            machine.fails_at("into_place()");
        }
        let wiki = installed(&app).await?;
        let backup = backed_up(&wiki, endpoint).await?;
        let web = wiki.image("web");
        let cut = cut_off(&wiki, None, "rm --force --volumes APP-web", Command::NeverHappens).await?;
        let push = deploys::start_or_wait(&wiki.service().await?, wiki.hub()).await?;
        wiki.put("fail", ".");
        tried(&app, cut.id).await?;

        app.post(format!("/backups/{}/restores", backup.uuid))
            .with_cookies_from(&session)
            .form([("server", nas.uuid.to_string()), ("accepts", "slight".to_owned())])
            .await
            .assert_redirect();
        let restore = restored(&wiki).await?;

        assert_eq!(restore.status, "failed", "{case}");
        let says = log(&restore);
        assert!(
            says.trim_end().ends_with("The service stays on its machine."),
            "{case}: {says}"
        );
        assert_eq!(
            says.contains("Nothing was changed: "),
            case != "failed swap",
            "{case}: {says}"
        );
        assert_eq!(restore.changed, Some(false), "{case}");
        assert_eq!(wiki.service().await?.server_id, None, "{case}");
        let row = Deployment::find_or_fail(cut.id).await?;
        assert!(row.status == "running" && row.held.is_some(), "{case}: {}", log(&row));

        wiki.take("fail");
        let ended = tended(&app, &wiki, cut.id).await?;
        assert_eq!(ended.status, "succeeded", "{case}: {}", log(&ended));
        assert_eq!(wiki.runs("web"), Some(web), "{case}");
        let push = Deployment::query().filter(Deployment::uuid.eq(push.uuid));
        until(async || Ok(push.clone().first_or_fail().await?.status == "succeeded")).await?;
        assert_eq!(wiki.containers(), ["db", "web"], "{case}");
        let service = wiki.service().await?;
        assert_eq!(service.status, "running", "{case}");
        assert!(rollbacks::current(&service).await?.is_some(), "{case}");
        wiki.removed().await?;
    }

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_service_leaves_a_machine_that_is_gone_for_good(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("10.213.7.2:3900/*", client::response().body(ARCHIVE));
    let session = unlocked(&app).await?;
    let (_, nas) = nas("nas-gone.test").await?;
    let wiki = installed(&app).await?;
    let (stuck, push) = waiting_for_its_machine(&app, &wiki).await?;
    let backup = backed_up(&wiki, STORAGE).await?;
    let restore = async |server: String| {
        app.post(format!("/backups/{}/restores", backup.uuid))
            .with_cookies_from(&session)
            .form([("server", server.as_str()), ("accepts", "major")])
            .await
            .assert_redirect();
        Deployment::query()
            .filter(Deployment::action.eq("restore"))
            .count()
            .await
    };

    assert_eq!(restore("local".into()).await?, 0, "the machine it waits for");
    assert_eq!(Deployment::find_or_fail(stuck.id).await?.status, "running");
    let calls = wiki.calls().len();
    assert_eq!(restore(nas.uuid.to_string()).await?, 1);
    let done = restored(&wiki).await?;
    assert_eq!(done.status, "succeeded", "{}", log(&done));

    let given_up = Deployment::find_or_fail(stuck.id).await?;
    assert_eq!(given_up.status, "failed");
    assert!(given_up.held.is_none() && given_up.changed == Some(true));
    assert!(log(&given_up).contains("Given up: the service was restored on another machine."));
    assert_eq!(Deployment::find_or_fail(push.id).await?.status, "cancelled");
    assert_eq!(wiki.service().await?.server_id, Some(nas.id));
    assert_eq!(wiki.calls().len(), calls, "the machine is not asked");
    assert_eq!(failures_told().await?, 0);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_replaced_machine_gets_everything_back_from_backups(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("10.213.7.2:3900/*", client::response().body(ARCHIVE));
    let (_, nas) = nas("nas-replaced.test").await?;
    let wiki = installed(&app).await?;
    let (stuck, _) = waiting_for_its_machine(&app, &wiki).await?;
    let mut service = wiki.service().await?;
    update!(service {
        server_id: Some(nas.id)
    })
    .await?;

    assert_eq!(restores::restore_server(&nas, &wiki.hub()).await?.started, 0);
    let row = Deployment::find_or_fail(stuck.id).await?;
    assert_eq!(row.status, "running", "without a backup it is not given up");
    backed_up(&wiki, STORAGE).await?;
    assert_eq!(restores::restore_server(&nas, &wiki.hub()).await?.started, 1);
    let done = restored(&wiki).await?;
    assert_eq!(done.status, "succeeded", "{}", log(&done));

    assert_eq!(Deployment::find_or_fail(stuck.id).await?.status, "failed");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_service_can_be_forgotten_while_its_machine_is_silent(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let wiki = installed(&app).await?;
    waiting_for_its_machine(&app, &wiki).await?;
    let calls = wiki.calls().len();

    app.delete(format!("/services/{}", wiki.service.uuid))
        .with_cookies_from(&session)
        .form([("forget", "1")])
        .await
        .assert_redirect();

    assert!(Service::find(wiki.service.id).await?.is_none());
    app.tick("cut-off-rollouts").await?;
    assert_eq!(wiki.calls().len(), calls, "the machine is not asked");

    Ok(())
}

/// Takes the hub away between the commit and the first removal, after a deploy of a new `web`.
async fn committed(wiki: &Wiki, compose: &str) -> laravel::Result<(String, Deployment)> {
    wiki.image("web");
    wiki.save_compose("one", compose).await?;
    let first = wiki.deploy().await?;
    assert_eq!(first.status, "succeeded", "{}", log(&first));
    let web = wiki.image("web");
    let cut = cut_off(wiki, None, "rm --force --volumes APP-web", Command::NeverHappens).await?;
    assert_eq!(phase(&cut), Phase::Commit);

    Ok((web, cut))
}

const CHECKED: &str = "  web:\n    image: APP-web:latest\n    healthcheck: {test: x}\n";

#[laravel::test(app = crate::hub)]
async fn one_that_a_commit_started_again_is_asked_for_its_health(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    let (web, cut) = committed(&wiki, CHECKED).await?;
    let old = wiki.about("web", "id");
    std::fs::write(wiki.path("next.web").join("state"), "exited\n")?;
    wiki.put("sick", &web);

    let ended = tended(&app, &wiki, cut.id).await?;

    assert_eq!(ended.status, "failed", "{}", log(&ended));
    assert!(
        log(&ended).contains("▸ Start web again, which is down"),
        "{}",
        log(&ended)
    );
    assert!(
        log(&ended).contains("✗ web turned unhealthy after it was proven. The old web still runs."),
        "{}",
        log(&ended)
    );
    assert_eq!(wiki.about("web", "id"), old);
    assert_eq!(wiki.containers(), ["web"]);

    Ok(())
}

/// Older hubs didn't write down whether a check proved it.
#[laravel::test(app = crate::hub)]
async fn a_commit_of_an_older_hub_asks_for_the_health_as_well(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    let (web, mut cut) = committed(&wiki, CHECKED).await?;
    let old = wiki.about("web", "id");
    let mut held: serde_json::Value = serde_json::from_str(cut.held.as_deref().unwrap())?;
    held["new"][0].as_object_mut().unwrap().remove("checked").unwrap();
    update!(cut {
        held: Some(held.to_string())
    })
    .await?;
    abandoned_by_its_hub(cut.id).await?;
    wiki.put("sick", &web);

    let ended = tended(&app, &wiki, cut.id).await?;

    assert_eq!(ended.status, "failed", "{}", log(&ended));
    assert_eq!(wiki.about("web", "id"), old, "{}", log(&ended));

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_container_that_has_its_name_already_still_has_to_run(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let web = wiki.image("web");
    let cut = cut_off(&wiki, None, "rename", Command::StillHappens).await?;
    assert_eq!(wiki.runs("web"), Some(web.clone()));
    std::fs::write(wiki.path("web").join("state"), "exited\n")?;
    wiki.put("crashes", &web);

    let ended = tended(&app, &wiki, cut.id).await?;

    assert_eq!(ended.status, "failed", "{}", log(&ended));
    assert!(
        log(&ended).contains("✗ web went down after it was proven and doesn't stay up"),
        "{}",
        log(&ended)
    );
    assert!(log(&ended).trim_end().ends_with("Deploy it again."), "{}", log(&ended));
    assert_eq!(wiki.about("web", "image"), Some(web), "nothing is left to go back to");
    assert_eq!(wiki.containers(), ["db", "web"]);
    assert_eq!(wiki.service().await?.status, "failed");

    Ok(())
}

/// Two services write the same volume, so the old one of either is in the way of the new one of the other.
#[laravel::test(app = crate::hub)]
async fn one_that_fell_stays_while_nothing_can_serve_in_its_place(app: Application) -> laravel::Result<()> {
    let of = |service: &str| {
        format!("  {service}:\n    image: APP-{service}:1\n    healthcheck: {{test: x}}\n    volumes: ['data:/d']\n")
    };
    let volumes = "volumes: {data: {}}\n";
    let both = format!("{}{}{volumes}", of("web"), of("worker"));
    let cut = async |at: &str, command: Command| -> laravel::Result<(Wiki, String, String, Deployment)> {
        let wiki = Wiki::new(&app).await?;
        wiki.image("web");
        wiki.image("worker");
        wiki.save_compose("one", &both).await?;
        assert_eq!(wiki.deploy().await?.status, "succeeded");
        let (web, worker) = (wiki.image("web"), wiki.image("worker"));
        let cut = cut_off(&wiki, None, at, command).await?;
        assert_eq!(phase(&cut), Phase::Commit);
        Ok((wiki, web, worker, cut))
    };

    for (at, command, name) in [
        ("rename", Command::StillHappens, "web"),
        ("rename", Command::NeverHappens, "next.web"),
        ("rm --force --volumes APP-web", Command::NeverHappens, "next.web"),
    ] {
        for how in ["down", "paused", "unhealthy"] {
            let (wiki, web, worker, cut) = cut(at, command).await?;
            let state = |state: &str| std::fs::write(wiki.path(name).join("state"), format!("{state}\n"));
            match how {
                "down" => {
                    wiki.put("crashes", &web);
                    state("exited")?;
                }
                "paused" => state("paused")?,
                _ => wiki.put("sick", &web),
            }

            let ended = tended(&app, &wiki, cut.id).await?;

            let what = format!("{at} {how}: {}", log(&ended));
            assert_eq!(ended.status, "failed", "{what}");
            assert!(log(&ended).trim_end().ends_with("Deploy it again."), "{what}");
            assert_eq!(wiki.containers(), ["web", "worker"], "{what}");
            assert_eq!(wiki.about("web", "image"), Some(web), "{what}");
            assert_eq!(wiki.runs("worker"), Some(worker), "{what}");
            wiki.removed().await?;
        }
    }

    // The old worker has nobody else to wait for once both new ones are away.
    let (wiki, web, worker, row) = cut("rename", Command::StillHappens).await?;
    let old = wiki.about("worker", "id");
    wiki.put("sick", &format!("{web}\n{worker}"));
    let ended = tended(&app, &wiki, row.id).await?;
    assert_eq!(ended.status, "failed", "{}", log(&ended));
    assert_eq!(wiki.containers(), ["worker"], "{}", log(&ended));
    assert!(wiki.runs("worker").is_some() && wiki.about("worker", "id") == old);
    wiki.removed().await?;

    // One that was called otherwise is what there was before it.
    let wiki = Wiki::new(&app).await?;
    wiki.image("web");
    wiki.save_compose("one", &format!("{}{volumes}", of("web"))).await?;
    assert_eq!(wiki.deploy().await?.status, "succeeded");
    let worker = wiki.image("worker");
    wiki.save_compose("two", &format!("{}{volumes}", of("worker"))).await?;
    let cut = cut_off(&wiki, None, "rename", Command::StillHappens).await?;
    wiki.put("sick", &worker);
    let ended = tended(&app, &wiki, cut.id).await?;
    assert!(
        log(&ended)
            .trim_end()
            .ends_with("The old web runs again. Deploy it again."),
        "{}",
        log(&ended)
    );
    assert_eq!(wiki.containers(), ["web"]);
    assert!(wiki.runs("web").is_some());

    Ok(())
}

/// An unwell container is more than one that nobody could use before.
#[laravel::test(app = crate::hub)]
async fn one_that_fell_stays_where_the_old_one_did_not_run(app: Application) -> laravel::Result<()> {
    let with_port = format!("{CHECKED}    ports: ['8080:80']\n");
    for (compose, before) in [
        (with_port.as_str(), "stopped"),
        (with_port.as_str(), "exited"),
        (CHECKED, "stopped"),
        (CHECKED, "exited"),
    ] {
        for how in ["paused", "unhealthy"] {
            let wiki = Wiki::new(&app).await?;
            let old = wiki.image("web");
            wiki.save_compose("one", compose).await?;
            assert_eq!(wiki.deploy().await?.status, "succeeded");
            std::fs::write(wiki.path("web").join("state"), format!("{before}\n"))?;
            wiki.put("crashes", &old);
            let web = wiki.image("web");
            let cut = cut_off(&wiki, None, "rm --force --volumes APP-web", Command::NeverHappens).await?;
            assert_eq!(phase(&cut), Phase::Commit);
            match how {
                "paused" => std::fs::write(wiki.path("next.web").join("state"), "paused\n")?,
                _ => wiki.put("sick", &web),
            }

            let ended = tended(&app, &wiki, cut.id).await?;

            let what = format!("{before} {how}: {}", log(&ended));
            assert_eq!(ended.status, "failed", "{what}");
            assert!(log(&ended).trim_end().ends_with("Deploy it again."), "{what}");
            assert!(!log(&ended).contains("runs again"), "{what}");
            assert_eq!(wiki.containers(), ["web"], "{what}");
            assert_eq!(wiki.about("web", "image"), Some(web), "{what}");
            wiki.removed().await?;
        }
    }

    // A job that was through is as good as it was.
    let wiki = Wiki::new(&app).await?;
    wiki.image("web");
    wiki.save_compose("one", "  web:\n    image: APP-web:latest\n    restart: 'no'\n")
        .await?;
    assert_eq!(wiki.deploy().await?.status, "succeeded");
    std::fs::write(wiki.path("web").join("state"), "stopped\n")?;
    let old = wiki.about("web", "id");
    wiki.image("web");
    let cut = cut_off(&wiki, None, "rm --force --volumes APP-web", Command::NeverHappens).await?;
    std::fs::write(wiki.path("next.web").join("state"), "exited\n")?;
    let ended = tended(&app, &wiki, cut.id).await?;
    assert_eq!(wiki.about("web", "id"), old, "{}", log(&ended));

    Ok(())
}

/// The old api needs both volumes' new writers away but one, and that one keeps the old web down.
#[laravel::test(app = crate::hub)]
async fn a_service_that_a_commit_leaves_without_a_container_is_named(app: Application) -> laravel::Result<()> {
    let of = |service: &str, volumes: &str| {
        format!("  {service}:\n    image: APP-{service}:1\n    healthcheck: {{test: x}}\n    volumes: [{volumes}]\n")
    };
    let compose = format!(
        "{}{}{}volumes: {{one: {{}}, two: {{}}}}\n",
        of("api", "'two:/two'"),
        of("web", "'one:/one', 'two:/two'"),
        of("worker", "'one:/one'")
    );
    let wiki = Wiki::new(&app).await?;
    wiki.save_compose("one", &compose).await?;
    assert_eq!(wiki.deploy().await?.status, "succeeded");
    let old = wiki.about("api", "id");
    let (api, web, worker) = (wiki.image("api"), wiki.image("web"), wiki.image("worker"));
    let cut = cut_off(&wiki, None, "rm --force --volumes APP-api", Command::NeverHappens).await?;
    assert_eq!(phase(&cut), Phase::Commit);
    wiki.put("sick", &format!("{api}\n{web}"));

    let ended = tended(&app, &wiki, cut.id).await?;

    assert_eq!(ended.status, "failed");
    assert!(
        log(&ended)
            .trim_end()
            .ends_with("The old api runs again. Nothing of web runs. Deploy it again."),
        "{}",
        log(&ended)
    );
    assert!(wiki.runs("api").is_some() && wiki.about("api", "id") == old);
    assert_eq!((wiki.runs("web"), wiki.runs("worker")), (None, Some(worker)));

    Ok(())
}

/// The new one served until it fell, however long that was.
#[laravel::test(app = crate::hub)]
async fn an_old_container_that_stands_in_after_a_commit_claims_no_down_time(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    let (web, cut) = committed(&wiki, SERVICES).await?;
    app.travel(2.hours());
    std::fs::write(wiki.path("next.web").join("state"), "exited\n")?;
    wiki.put("crashes", &web);

    let ended = tended(&app, &wiki, cut.id).await?;

    assert!(log(&ended).contains("▸ Start the old web again"), "{}", log(&ended));
    assert!(!log(&ended).contains("web was down for 7"), "{}", log(&ended));

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_new_container_that_somebody_paused_replaces_nothing(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    let (_, cut) = committed(&wiki, SERVICES).await?;
    let old = standing(&wiki);
    std::fs::write(wiki.path("next.web").join("state"), "paused\n")?;

    let ended = tended(&app, &wiki, cut.id).await?;

    assert_eq!(ended.status, "failed", "{}", log(&ended));
    assert!(
        log(&ended).contains("✗ web was paused after it was proven. The old web runs again. Deploy it again."),
        "{}",
        log(&ended)
    );
    // Its old container was put aside, and has its policy back.
    assert_eq!(wiki.about("web", "id"), old[1][0]);
    assert_eq!(wiki.about("web", "restart").as_deref(), Some("always"));
    assert!(wiki.runs("web").is_some());

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn one_that_may_end_takes_over_only_after_a_good_end(app: Application) -> laravel::Result<()> {
    let with = |restart: &str| format!("  web:\n    image: APP-web:latest\n    restart: '{restart}'\n");
    for (restart, state, takes_over) in [
        ("on-failure:1", "exited", false),
        ("on-failure:1", "stopped", true),
        ("no", "exited", false),
        ("no", "stopped", true),
    ] {
        let wiki = Wiki::new(&app).await?;
        let (web, cut) = committed(&wiki, &with(restart)).await?;
        let old = wiki.about("web", "id");
        let starts = wiki.about("next.web", "starts");
        std::fs::write(wiki.path("next.web").join("state"), format!("{state}\n"))?;
        wiki.put("crashes", &web);
        let before = wiki.calls().len();

        let ended = tended(&app, &wiki, cut.id).await?;

        let what = format!("{restart} {state}: {}", log(&ended));
        assert_eq!(ended.status == "succeeded", takes_over, "{what}");
        assert_eq!(wiki.about("web", "image") == Some(web), takes_over, "{what}");
        if takes_over {
            assert_eq!(wiki.about("web", "starts"), starts, "{what}");
        } else {
            assert_eq!(wiki.about("web", "id"), old, "{what}");
        }
        let new = wiki.calls()[before..]
            .iter()
            .filter(|call| call.starts_with("start"))
            .count();
        let is_tried_again = !takes_over && restart != "no";
        assert!(is_tried_again || new <= 1, "a job is not run twice: {what}");
        wiki.removed().await?;
    }

    Ok(())
}

/// What is saved belongs to the version that runs in the end.
#[laravel::test(app = crate::hub)]
async fn a_rollback_that_falls_late_saves_and_marks_nothing(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    let (good, one) = wiki.release("one").await?;
    let (_, two) = wiki.release("two").await?;
    let cut = cut_off(
        &wiki,
        Some(&good),
        "rm --force --volumes APP-web",
        Command::NeverHappens,
    )
    .await?;
    assert_eq!(phase(&cut), Phase::Commit);
    std::fs::write(wiki.path("next.web").join("state"), "exited\n")?;
    wiki.put("crashes", &one);

    let ended = tended(&app, &wiki, cut.id).await?;

    assert_eq!(ended.status, "failed", "{}", log(&ended));
    assert_eq!(wiki.runs("web"), Some(two));
    assert!(wiki.service().await?.compose.starts_with("# two"));
    let marked = ImageUpdate::query().filter(ImageUpdate::rolled_back.is_not_null());
    assert!(!marked.exists().await?);

    Ok(())
}
