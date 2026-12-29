//! Snapshots, rollbacks and cancelled deploys, against a stand-in for `podman`.

use app::config::hub::Hub;
use app::models::{Backup, Deployment, Maintenance, Notification, Project, Server, Service};
use app::support::backup_identity::Repository;
use app::support::deploys::{self, Action};
use app::support::{git, operations, rollbacks};
use laravel::db;
use laravel::http::client;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use sha2::{Digest, Sha256};

mod wiki;

use wiki::{Wiki, commit_during_a_save, hub, hub_with_a_file, is_gone, remove_image, unlocked, until};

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
async fn the_page_says_when_what_is_saved_does_not_run(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let wiki = Wiki::new(&app).await?;
    let undeployed = async |expected: Option<Vec<&str>>| {
        app.get(format!("/services/{}", wiki.service.uuid))
            .with_cookies_from(&session)
            .await
            .assert_inertia()
            .equals("undeployed", expected);
    };
    undeployed(None).await;
    wiki.release("one").await?;
    undeployed(None).await;

    let mut service = Service::find_or_fail(wiki.service.id).await?;
    let deployed = service.compose.clone();
    let cache = deployed.replacen(
        "services:\n",
        "services:\n  cache:\n    image: docker.io/library/redis:8\n",
        1,
    );
    update!(service { compose: cache }).await?;
    undeployed(Some(vec!["cache"])).await;

    update!(service {
        compose: deployed,
        env: Some("VERSION=two\n")
    })
    .await?;
    undeployed(Some(vec![])).await;

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_deploy_that_failed_keeps_what_ran_before_current(app: Application) -> laravel::Result<()> {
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

    wiki.put("fail", "^start next");
    assert_eq!(wiki.deploy().await?.status, "failed");
    row(2, true).await;

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_rollback_runs_the_old_images_and_brings_their_settings_back(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let wiki = Wiki::new(&app).await?;
    let (mut good, good_web) = wiki.release("one").await?;
    let source = Repository {
        url: "https://git.home.test/one.git".into(),
        branch: "main".into(),
        path: "compose.yaml".into(),
        commit: Some("1111".into()),
    };
    update!(good {
        git_source: Some(db::Json(source.clone()))
    })
    .await?;
    let (_, bad_web) = wiki.release("two").await?;
    assert_eq!(wiki.runs("web"), Some(bad_web));
    git::save_file(
        &wiki.service,
        "web/Dockerfile",
        "FROM alpine\n",
        None,
        git::Opened::Nothing,
    )
    .await?;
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
    assert_eq!(rollback.git_source.map(|source| source.0), Some(source));
    assert_eq!(wiki.runs("web"), Some(good_web.clone()));
    let calls = wiki.calls().split_off(before);
    assert!(!calls.iter().any(|call| call.starts_with("pull")), "{calls:?}");
    let start = calls
        .iter()
        .find(|call| call.contains("-web ") && call.starts_with("create"));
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

    remove_image(&web);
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
    remove_image(&old_web);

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
    wiki.put("fail", "^start next");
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
async fn ten_failures_in_a_row_leave_the_version_that_runs(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let wiki = Wiki::new(&app).await?;
    let (one, first) = wiki.release("one").await?;
    let (two, _) = wiki.release("two").await?;
    // The old ones go right after a deploy has ended.
    let left = async |count: u64| until(async || Ok(Deployment::query().count().await? == count)).await;
    let failed = fail_to_deploy(&wiki, 9).await?;
    // The second one is the tenth.
    left(11).await?;

    fail_to_deploy(&wiki, 2).await?;

    left(12).await?;
    assert!(Deployment::find(failed).await?.is_none(), "the oldest failure went");
    let current = rollbacks::current(&wiki.service().await?).await?;
    assert_eq!(current.map(|current| current.id), Some(two.id));
    assert!(!is_gone(&first));
    app.get(format!("/deployments/{}/rollback", one.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_json_path("reason", json!(null));

    // The Stop is older than the last ten, and still says that nothing runs.
    let stop = deploys::start(&wiki.service().await?, Action::Stop, wiki.hub()).await?;
    assert_eq!(wiki.ended(stop.id).await?.status, "succeeded");
    fail_to_deploy(&wiki, 11).await?;
    // Ten failures, the Stop and the two versions.
    left(13).await?;
    assert!(Deployment::find(stop.id).await?.is_some());
    assert!(rollbacks::current(&wiki.service().await?).await?.is_none());
    let last = wiki.latest().await?.log.unwrap_or_default();
    assert!(last.contains("None of its containers runs."), "{last}");

    Ok(())
}

/// Lets so many deploys fail before they touch a container, and answers with the first.
async fn fail_to_deploy(wiki: &Wiki, times: usize) -> laravel::Result<u64> {
    wiki.put("fail", "^pull");
    let mut first = None;
    for _ in 0..times {
        let failed = wiki.deploy().await?;
        assert_eq!(failed.status, "failed");
        first.get_or_insert(failed.id);
    }
    wiki.take("fail");

    Ok(first.expect("at least one"))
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
    assert_eq!(wiki.runs("web"), Some(web.clone()));
    assert_eq!(wiki.service().await?.status, "running");

    let log = cancelled("^start next.*-web").await?;
    assert!(log.contains("refused by the test"), "{log}");
    assert!(log.contains("The version before it never stopped."), "{log}");
    assert_eq!(wiki.runs("web"), Some(web));
    assert_eq!(wiki.service().await?.status, "running");

    // A deploy that ends after them and is told of, so theirs would have been by now.
    wiki.put("fail", "^pull");
    assert_eq!(wiki.deploy().await?.status, "failed");
    until(async || Ok(Notification::query().count().await? > 0)).await?;
    let told = Notification::query().pluck(Notification::title).await?;
    assert_eq!(told, ["Wiki: deploy failed"]);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_cancel_counts_until_the_old_containers_go(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    let (_, web) = wiki.release("one").await?;
    let cancelled_during = async |step: &str, answer: deploys::Cancellation| -> laravel::Result<Deployment> {
        wiki.put("hold", step);
        let before = wiki.calls().len();
        let mut deployment = deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub()).await?;
        let is_held = |call: &String| call.starts_with(step.trim_start_matches('^'));
        until(async || Ok(wiki.calls()[before..].iter().any(is_held))).await?;
        assert_eq!(deploys::cancel(&mut deployment).await?, answer);
        wiki.take("hold");
        wiki.ended(deployment.id).await
    };

    // The last container starts...
    wiki.save("two").await?;
    let deployment = cancelled_during("^start next", deploys::Cancellation::Asked).await?;
    assert_eq!(deployment.status, "cancelled");
    let log = deployment.log.unwrap_or_default();
    assert!(
        log.contains("Cancelled before the old containers were removed. The version before it never stopped."),
        "{log}"
    );
    assert_eq!(wiki.runs("web"), Some(web));
    assert_eq!(wiki.containers(), ["db", "web"]);

    // ...and the old one is gone already.
    let newer = wiki.save("three").await?;
    let mut deployment = cancelled_during("^rename", deploys::Cancellation::Finishing).await?;
    assert_eq!(deployment.status, "succeeded", "{:?}", deployment.log);
    assert_eq!(wiki.runs("web"), Some(newer));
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

#[laravel::test(app = crate::hub_with_a_file)]
async fn a_save_at_the_commit_of_a_rollback_is_not_overwritten(app: Application) -> laravel::Result<()> {
    app.command("migrate --force").await.assert_successful();
    let wiki = Wiki::new(&app).await?;
    let (good, _) = wiki.release("one").await?;
    let (newest, _) = wiki.release("two").await?;
    // As it stands when only the end is left to do.
    let started = deploys::claim_rollback(&wiki.service().await?, &good).await?;
    let mut rollback = started.expect("nothing else is going on");
    let replaces = fingerprint(&wiki.service().await?);
    let held = json!({ "phase": "commit", "status": "running", "save": { "kind": "rollback", "replaces": replaces } });
    update!(rollback {
        status: "running",
        compose: good.compose.clone(),
        env: good.env.clone(),
        // The same as before, so nothing else is written first.
        images: newest.images.clone(),
        held: Some(held.to_string()),
    })
    .await?;

    let rollback = commit_during_a_save(&wiki, rollback, "# two", "# edited").await?;

    let log = rollback.log.unwrap_or_default();
    assert_eq!(rollback.status, "succeeded", "{log}");
    assert!(log.contains("were changed while this ran"), "{log}");
    let saved = wiki.service().await?;
    assert!(saved.compose.starts_with("# edited"), "{}", saved.compose);
    assert_eq!(saved.variables()["PASSWORD"], "secret-of-two");

    Ok(())
}

/// Like the hub's own, of what a service has saved.
fn fingerprint(service: &Service) -> String {
    let mut bytes = Vec::new();
    let env = service.env.as_deref().map(String::as_str);
    for part in [Some(service.compose.as_str()), env, service.commit.as_deref()] {
        bytes.extend(part.map_or(0, |part| part.len() as u64 + 1).to_le_bytes());
        bytes.extend(part.unwrap_or_default().as_bytes());
    }

    hex::encode(Sha256::digest(&bytes))
}

#[laravel::test(app = crate::hub)]
async fn what_a_rollback_returns_to_is_kept_from_its_first_moment(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    let (oldest, _) = wiki.release("one").await?;
    // Nine more of the same images, so the oldest is no version of its own.
    for _ in 0..9 {
        create!(Deployment {
            service: &wiki.service,
            action: "deploy",
            status: "succeeded",
            images: oldest.images.clone(),
            changed: Some(true),
            finished_at: laravel::now(),
        })
        .await?;
    }
    let service = wiki.service().await?;

    let rollback = deploys::claim_rollback(&service, &oldest).await?.unwrap();
    assert_eq!(rollback.restores_id, Some(oldest.id));
    rollbacks::trim(&service).await?;
    assert!(Deployment::find(oldest.id).await?.is_some());

    // One that is gone all the same ends the rollback instead of leaving it to time out.
    oldest.delete().await?;
    deploys::running(rollback.id, Action::Deploy, wiki.hub()).await?;
    let rollback = Deployment::find_or_fail(rollback.id).await?;
    assert_eq!(rollback.status, "failed");
    assert!(rollback.log.unwrap_or_default().contains("no longer on record"));
    assert_eq!(wiki.service().await?.status, "running");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn another_service_leaves_the_images_a_rollback_is_on_its_way_to(app: Application) -> laravel::Result<()> {
    let mut settings = Maintenance::current().await?;
    update!(settings { kept_versions: 5 }).await?;
    let wiki = Wiki::new(&app).await?;
    let (oldest, image) = wiki.release("one").await?;
    wiki.release("two").await?;
    wiki.release("three").await?;
    let other = Wiki::new(&app).await?;
    other.save("one").await?;
    other.put("image-web", &image);
    assert_eq!(other.deploy().await?.status, "succeeded");
    assert_eq!(other.runs("web").as_ref(), Some(&image));
    update!(settings { kept_versions: 1 }).await?;

    let before = wiki.calls().len();
    wiki.put("hold", "^create .*next");
    let rollback = deploys::start_rollback(&wiki.service().await?, &oldest, wiki.hub()).await?;
    until(async || Ok(wiki.calls()[before..].iter().any(|call| call.starts_with("create")))).await?;
    other.release("two").await?;
    assert!(!is_gone(&image), "the rollback has no container of it yet");
    wiki.take("hold");

    let rollback = wiki.ended(rollback.expect("nothing else is going on").id).await?;
    assert_eq!(rollback.status, "succeeded", "{}", rollback.log.unwrap_or_default());
    assert_eq!(wiki.runs("web"), Some(image));

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn one_image_that_is_gone_hides_no_other(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    let (deployment, web) = wiki.release("one").await?;
    let db = deployment.images.unwrap().0["db"].clone();
    let service = wiki.service().await?;
    let left =
        async || -> laravel::Result<Vec<String>> { Ok(rollbacks::on_record(&service).await?.into_iter().collect()) };

    rollbacks::forget_image(None, &web).await?;
    assert_eq!(left().await?, std::slice::from_ref(&db));
    let mut row = Deployment::find_or_fail(deployment.id).await?;
    assert!(row.images_gone, "there is no way back to it");
    rollbacks::forget_image(None, &db).await?;
    assert!(left().await?.is_empty());

    // A row from before the hub noted which ones: it asks the machine again.
    update!(row {
        gone_images: None::<db::Json<Vec<String>>>
    })
    .await?;
    assert_eq!(left().await?.len(), 2);

    Ok(())
}

/// What a restore leaves behind: no container, and a status that is up to the next deploy.
async fn restored(wiki: &Wiki) -> laravel::Result<()> {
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
    wiki.put("fail", "^create .*-web:latest$");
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
async fn a_rollback_cancelled_halfway_leaves_the_newer_version(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    let (good, _) = wiki.release("one").await?;
    let (_, web) = wiki.release("two").await?;
    let before = wiki.calls().len();
    wiki.put("hold", "^start next");

    let started = deploys::start_rollback(&wiki.service().await?, &good, wiki.hub()).await?;
    let mut rollback = started.expect("nothing else is going on");
    until(async || Ok(wiki.calls()[before..].iter().any(|call| call.starts_with("start next")))).await?;
    assert_eq!(deploys::cancel(&mut rollback).await?, deploys::Cancellation::Asked);
    wiki.take("hold");
    let rollback = wiki.ended(rollback.id).await?;

    let log = rollback.log.unwrap_or_default();
    assert_eq!(rollback.status, "cancelled");
    assert!(log.contains("stay as they were before the rollback"), "{log}");
    assert!(log.contains("The version before it never stopped."), "{log}");
    assert_eq!(wiki.runs("web"), Some(web));
    assert!(wiki.service().await?.compose.starts_with("# two"));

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
async fn a_failed_deploy_is_undone_and_no_rollback_follows(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let wiki = Wiki::new(&app).await?;
    let (good, web) = wiki.release("one").await?;
    let started = wiki.about("web", "starts");

    for fail in ["^pull", "^create", "^start next", "^update"] {
        wiki.save("two").await?;
        wiki.put("fail", fail);
        let failed = wiki.deploy().await?;

        let log = failed.log.unwrap_or_default();
        assert_eq!(failed.status, "failed", "{log}");
        assert!(log.contains("refused by the test"), "{log}");
        assert!(failed.held.is_none() && failed.changed == Some(false));
        assert_eq!(wiki.latest().await?.id, failed.id);
        let service = wiki.service().await?;
        assert_eq!(service.status, "running", "{fail}");
        assert!(service.compose.starts_with("# two"), "what was saved stays saved");
        assert_eq!(wiki.runs("web").as_ref(), Some(&web));
        assert_eq!(wiki.about("web", "starts"), started, "it never stopped");
        assert_eq!(wiki.containers(), ["db", "web"]);
        let current = rollbacks::current(&service).await?;
        assert_eq!(current.map(|current| current.id), Some(good.id));
    }

    until(async || Ok(Notification::query().count().await? == 4)).await?;
    let told = Notification::query().pluck(Notification::body).await?;
    for body in told.into_iter().flatten() {
        assert!(body.ends_with("The version before it still runs."), "{body}");
    }

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_deploy_whose_container_keeps_exiting_is_undone(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    let (_, good_web) = wiki.release("one").await?;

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
    assert_eq!(wiki.latest().await?.id, failed.id);
    assert_eq!(wiki.runs("web"), Some(good_web));

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_first_deploy_that_fails_leaves_no_container(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    wiki.save("one").await?;
    wiki.put("fail", "^start next.*-web");

    let failed = wiki.deploy().await?;

    assert_eq!(failed.status, "failed");
    let log = failed.log.unwrap_or_default();
    assert!(!log.contains("version before it"), "{log}");
    assert_eq!(wiki.service().await?.status, "failed");
    assert!(wiki.containers().is_empty());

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
