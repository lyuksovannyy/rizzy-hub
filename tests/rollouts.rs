//! The safe redeploy against a stand-in for `podman`: whatever fails, and whenever somebody stops
//! it, what ran before runs again.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use app::config::hub::Hub;
use app::models::{Deployment, ImageChange, Notification, Project, Proxy, Server, Service, ServiceDomain};
use app::support::deploys::{self, Action, Trigger};
use app::support::rollouts::{self, Phase, Way};
use app::support::{operations, rollbacks};
use hub_ops::rollout::Existing;
use laravel::model::{create, update};
use laravel::testing::prelude::*;

mod wiki;

use wiki::{Wiki, hub, until};

/// A database that keeps data and a web server with a port, as most services have them.
const DB: &str = "  db:\n    image: APP-db:1\n    volumes: ['data:/d']\n    healthcheck: {test: [CMD, 'true']}\n";
const WEB: &str =
    "  web:\n    image: APP-web:latest\n    ports: ['8080:80']\n    depends_on: {db: {condition: service_healthy}}\n";
const VOLUMES: &str = "volumes: {data: {}}\n";

fn pair() -> String {
    format!("{DB}{WEB}{VOLUMES}")
}

/// What the machine has of the old version.
#[derive(Debug, PartialEq)]
struct Old(Vec<[Option<String>; 4]>);

impl Old {
    fn of(wiki: &Wiki, services: &[&str]) -> Self {
        let about = |service: &&str| ["id", "image", "state", "restart"].map(|what| wiki.about(service, what));
        Self(services.iter().map(about).collect())
    }
}

async fn installed(app: &Application) -> laravel::Result<Wiki> {
    let wiki = Wiki::new(app).await?;
    wiki.image("web");
    wiki.save_compose("one", &pair()).await?;
    let first = wiki.deploy().await?;
    assert_eq!(first.status, "succeeded", "{:?}", first.log);

    Ok(wiki)
}

/// Another service gets this name. Answers with the server whose proxy serves it.
async fn give_a_name(name: &str) -> laravel::Result<Server> {
    if let Some(proxy) = Proxy::query().first().await? {
        serve(&proxy, name).await?;
        return Server::find_or_fail(proxy.server_id).await;
    }
    let gateway = create!(Server {
        name: "gateway",
        host: "203.0.113.7",
        port: 22,
        username: "podman",
        public_key: "",
        wg_address: Some("10.213.7.1".to_owned()),
    })
    .await?;
    serve(&create!(Proxy { server: &gateway }).await?, name).await?;

    Ok(gateway)
}

async fn serve(proxy: &Proxy, name: &str) -> laravel::Result<()> {
    create!(ServiceDomain {
        proxy_id: proxy.id,
        hostname: name,
        protocol: "http",
        public_port: 443,
        scope: "internal",
        port: 8099,
    })
    .await?;

    Ok(())
}

fn log(deployment: &Deployment) -> &str {
    deployment.log.as_deref().unwrap_or_default()
}

fn place(log: &str, part: &str) -> usize {
    log.find(part).unwrap_or_else(|| panic!("no {part:?} in {log}"))
}

#[laravel::test(app = crate::hub)]
async fn whatever_fails_the_old_containers_run_again(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let good = wiki.latest().await?;
    let old = Old::of(&wiki, &["db", "web"]);
    let undone = async |what: &str| -> laravel::Result<String> {
        let failed = wiki.deploy().await?;
        let log = log(&failed).to_owned();
        assert_eq!(failed.status, "failed", "{what}: {log}");
        assert_eq!(Old::of(&wiki, &["db", "web"]), old, "{what}: {log}");
        assert_eq!(wiki.containers(), ["db", "web"], "{what}");
        assert_eq!(failed.changed, Some(false));
        assert!(failed.held.is_none() && failed.containers.is_none());
        let service = wiki.service().await?;
        assert_eq!(service.status, "running", "{what}");
        let current = rollbacks::current(&service).await?;
        assert_eq!(current.map(|current| current.id), Some(good.id));
        Ok(log)
    };

    // The web server alone changes.
    wiki.image("web");
    for step in ["^pull .*-web", "^image inspect", "^create", "^stop", "^start next"] {
        wiki.put("fail", step);
        let log = undone(step).await?;
        assert!(log.contains("refused by the test"), "{step}: {log}");
        assert!(
            log.contains("db is unchanged and keeps running") || !step.starts_with("^start"),
            "{log}"
        );
    }
    wiki.take("fail");

    let crashing = wiki.image("web");
    wiki.put("crashes", &crashing);
    let log = undone("a web server that ends at once").await?;
    assert!(
        log.contains(
            "✗ web doesn't stay up: it exited with code 2 and was started again 8 times. The version before it runs again."
        ),
        "{log}"
    );
    assert!(log.contains("The last lines of next."), "{log}");
    assert!(
        place(&log, "Stop the old web") < place(&log, "Start the old web again"),
        "{log}"
    );

    // The database changes as well.
    wiki.image("db");
    let log = undone("a web server that crashes").await?;
    assert!(
        place(&log, "Stop the old db") < place(&log, "Start the old db again"),
        "{log}"
    );
    assert!(
        place(&log, "Start the old db again") < place(&log, "Start the old web again"),
        "{log}"
    );
    assert!(
        log.contains("web doesn't stay up") && log.contains("The version before it runs again."),
        "{log}"
    );
    let down = |service: &str| log.matches(&format!("  {service} was down for ")).count();
    assert_eq!((down("db"), down("web")), (1, 1), "{log}");
    assert!(
        place(&log, "Start the old web again") < place(&log, "  web was down for "),
        "only once it is back: {log}"
    );

    let sick = wiki.image("db");
    wiki.put("sick", &sick);
    let log = undone("a database that turns unhealthy").await?;
    assert!(
        log.contains("✗ db turned unhealthy. The version before it runs again."),
        "{log}"
    );
    assert!(!log.contains("Stop the old web"), "{log}");
    assert!(
        log.contains("  db was down for ") && !log.contains("web was down for"),
        "{log}"
    );

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_deploy_can_be_cancelled_in_every_phase(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let old = Old::of(&wiki, &["db", "web"]);

    for (step, says) in [
        ("create", "No container was touched: what ran before still runs."),
        ("stop", "The version before it runs again."),
        ("start next", "The version before it runs again."),
    ] {
        wiki.image("web");
        let before = wiki.calls().len();
        wiki.put("hold", &format!("^{step}"));
        let mut deployment = deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub()).await?;
        until(async || Ok(wiki.calls()[before..].iter().any(|call| call.starts_with(step)))).await?;
        assert_eq!(deploys::cancel(&mut deployment).await?, deploys::Cancellation::Asked);
        wiki.take("hold");
        let deployment = wiki.ended(deployment.id).await?;

        assert_eq!(deployment.status, "cancelled", "{step}: {}", log(&deployment));
        assert!(log(&deployment).contains(says), "{step}: {}", log(&deployment));
        assert_eq!(Old::of(&wiki, &["db", "web"]), old, "{step}");
        assert_eq!(wiki.containers(), ["db", "web"], "{step}");
        assert_eq!(wiki.service().await?.status, "running");
    }

    Ok(())
}

/// The old database is down for the whole of a health wait, which can take minutes.
#[laravel::test(app = crate::hub)]
async fn a_cancel_ends_a_health_wait(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let old = Old::of(&wiki, &["db", "web"]);
    let slow = wiki.image("db");
    wiki.put("slow", &slow);
    let mut deployment = deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub()).await?;
    wiki.until_said(deployment.id, "▸ db: waiting to be healthy").await?;
    assert_eq!(wiki.runs("db"), None, "it stopped for the new one");

    assert_eq!(deploys::cancel(&mut deployment).await?, deploys::Cancellation::Asked);
    let asked = std::time::Instant::now();
    let ended = wiki.ended(deployment.id).await?;

    assert!(asked.elapsed() < Duration::from_secs(15), "{:?}", asked.elapsed());
    assert_eq!(ended.status, "cancelled", "{}", log(&ended));
    assert!(
        log(&ended).contains("✗ Cancelled before db was healthy. The version before it runs again."),
        "{}",
        log(&ended)
    );
    assert_eq!(Old::of(&wiki, &["db", "web"]), old);
    assert_eq!(wiki.containers(), ["db", "web"]);
    assert_eq!(wiki.service().await?.status, "running");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_deploy_replaces_only_what_changed(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let old = Old::of(&wiki, &["db"]);
    let web = wiki.image("web");
    let before = wiki.calls().len();

    let second = wiki.deploy().await?;

    assert_eq!(second.status, "succeeded", "{}", log(&second));
    assert_eq!(Old::of(&wiki, &["db"]), old);
    assert_eq!(wiki.runs("web"), Some(web));
    assert_eq!(wiki.about("web", "restart").as_deref(), Some("always"));
    let calls = wiki.calls().split_off(before);
    let app_name = &wiki.service.app_name;
    // The call that starts with this, or is this when it ends with a `$`.
    let at = |call: &str| {
        let call = call.replace("APP", app_name);
        let place = calls.iter().position(|c| match call.strip_suffix('$') {
            Some(whole) => c == whole,
            None => c.starts_with(&call),
        });
        place.unwrap_or_else(|| panic!("{call}: {calls:#?}"))
    };
    assert!(!calls.iter().any(|call| call.contains(" try.")), "{calls:#?}");
    // It waits for the database that kept running.
    let order = [
        at("create --name next.APP-web"),
        at("inspect --type container APP-db$"),
        at("stop APP-web"),
        at("update --restart no APP-web"),
        at("update --restart always next.APP-web"),
        at("start next.APP-web"),
        at("rm --force --volumes APP-web"),
        at("rename "),
    ];
    assert!(order.is_sorted(), "{order:?} {calls:#?}");
    // A busy machine takes its time.
    let (seconds, is_limit) = down_time(log(&second), "web");
    assert!((1..30).contains(&seconds) && !is_limit, "{}", log(&second));
    assert!(second.images.is_some() && second.held.is_none());
    assert_eq!(rollouts::placement(&second)["db"].id, old.0[0][0].clone().unwrap());

    // A name for the owner's eyes changes nothing, and what is made from other settings does.
    let named = pair().replace("  web:\n", "  web:\n    labels: {rizzy.name: Shop}\n");
    wiki.save_compose("three", &named).await?;
    let third = wiki.deploy().await?;
    assert_eq!(third.status, "succeeded");
    assert!(
        log(&third).contains("Nothing changed: every container already runs this version."),
        "{}",
        log(&third)
    );
    let current = rollbacks::current(&wiki.service().await?).await?;
    assert_eq!(current.map(|current| current.id), Some(third.id));
    wiki.save_compose("four", &named.replace("8080", "8081")).await?;
    let web = wiki.about("web", "id");
    assert_eq!(wiki.deploy().await?.status, "succeeded");
    assert_ne!(wiki.about("web", "id"), web);
    assert_eq!(Old::of(&wiki, &["db"]), old);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_container_that_is_slow_to_stop_is_not_down_meanwhile(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    wiki.image("web");
    let stop = format!("^stop {}-web", wiki.service.app_name);
    wiki.put("hold", &stop);
    let deployment = deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub()).await?;
    wiki.until_called(&stop[1..]).await?;
    laravel::task::sleep(Duration::from_secs(4)).await;
    wiki.take("hold");
    let deployment = wiki.ended(deployment.id).await?;

    assert_eq!(deployment.status, "succeeded", "{}", log(&deployment));
    let log = log(&deployment);
    let (down, took) = log
        .split_once("web was down for ")
        .and_then(|(_, rest)| rest.lines().next()?.split_once(" s, after its old container took "))
        .unwrap_or_else(|| panic!("{log}"));
    assert!(
        took.trim_end_matches(" s to stop").parse::<u32>().unwrap() >= 4,
        "{log}"
    );
    assert!(down.parse::<u32>().unwrap() < 4, "{log}");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_network_without_dns_is_told(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    wiki.save_compose("one", &pair()).await?;
    let said = "can't find each other by name";
    let first = wiki.deploy().await?;
    assert!(!log(&first).contains(said), "{}", log(&first));

    wiki.put("no-dns", "");
    let second = wiki.deploy().await?;
    assert_eq!(second.status, "succeeded", "{}", log(&second));
    assert!(log(&second).contains(said), "{}", log(&second));

    // One container has nobody to look for.
    wiki.save_compose("two", "  web:\n    image: APP-web:latest\n").await?;
    let alone = wiki.deploy().await?;
    assert_eq!(alone.status, "succeeded", "{}", log(&alone));
    assert!(!log(&alone).contains(said), "{}", log(&alone));

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_name_another_service_got_since_restarts_nobody(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let old = Old::of(&wiki, &["db", "web"]);
    let mut gateway = give_a_name("shop.internal").await?;

    let second = wiki.deploy().await?;

    assert_eq!(second.status, "succeeded", "{}", log(&second));
    assert_eq!(Old::of(&wiki, &["db", "web"]), old, "{}", log(&second));
    assert!(
        log(&second).contains("  Not known yet in what keeps running (db, web): shop.internal. Stop, then Deploy"),
        "{}",
        log(&second)
    );
    assert_eq!(log(&second).matches("shop.internal").count(), 1, "{}", log(&second));

    // Now it does know the name, which leads elsewhere later.
    wiki.save_compose("two", &pair().replace("8080", "8081")).await?;
    assert_eq!(wiki.deploy().await?.status, "succeeded");
    update!(gateway {
        wg_address: Some("10.213.7.9".to_owned())
    })
    .await?;
    let web = wiki.about("web", "id");
    let moved = wiki.deploy().await?;
    assert_eq!(moved.status, "succeeded", "{}", log(&moved));
    assert!(
        log(&moved).contains("▸ web is made again, because this is new to it or leads elsewhere now: shop.internal"),
        "{}",
        log(&moved)
    );
    assert_ne!(wiki.about("web", "id"), web);
    assert_eq!(Old::of(&wiki, &["db"]).0[..], old.0[..1]);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_container_is_told_to_lack_only_the_names_it_lacks(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    give_a_name("a.internal").await?;
    // Made again, so it knows the first name. The database beside it doesn't.
    wiki.save_compose("two", &pair().replace("8080", "8081")).await?;
    assert_eq!(wiki.deploy().await?.status, "succeeded");
    give_a_name("b.internal").await?;

    let last = wiki.deploy().await?;

    assert_eq!(last.status, "succeeded", "{}", log(&last));
    assert!(
        log(&last).contains(
            "  Not known yet in what keeps running (db): a.internal, b.internal; (web): b.internal. Stop, then Deploy"
        ),
        "{}",
        log(&last)
    );

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_new_name_replaces_what_mentions_it_and_no_database(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    // The image of a real database, which the hub knows calls nobody.
    let calling = pair().replace("APP-db:1", "docker.io/library/postgres:17").replace(
        "    ports:",
        "    environment: {SHOP: 'https://shop.internal/'}\n    ports:",
    );
    wiki.save_compose("one", &calling).await?;
    let first = wiki.deploy().await?;
    assert_eq!(first.status, "succeeded", "{}", log(&first));
    let (db, web) = (Old::of(&wiki, &["db"]), wiki.about("web", "id"));
    give_a_name("shop.internal").await?;

    let second = wiki.deploy().await?;

    assert_eq!(second.status, "succeeded", "{}", log(&second));
    assert_ne!(wiki.about("web", "id"), web, "{}", log(&second));
    assert_eq!(Old::of(&wiki, &["db"]), db, "{}", log(&second));
    assert!(log(&second).contains("▸ web is made again"), "{}", log(&second));
    assert!(!log(&second).contains("Not known yet"), "{}", log(&second));

    // Everything that asks for names has them now.
    let third = wiki.deploy().await?;
    assert!(log(&third).contains("Nothing changed"), "{}", log(&third));
    assert!(!log(&third).contains("shop.internal"), "{}", log(&third));

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_database_under_another_name_takes_the_data_over(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let old = Old::of(&wiki, &["db", "web"]);
    let postgres = wiki.image("postgres");
    let renamed = pair()
        .replace("  db:", "  postgres:")
        .replace("APP-db:1", "APP-postgres:1")
        .replace("{db:", "{postgres:");
    wiki.save_compose("two", &renamed).await?;

    wiki.put("crashes", &postgres);
    let failed = wiki.deploy().await?;
    assert_eq!(failed.status, "failed");
    assert!(
        log(&failed)
            .contains("✗ postgres exited with code 2 and was started again 8 times. The version before it runs"),
        "{}",
        log(&failed)
    );
    assert!(
        place(log(&failed), "Stop the old db") < place(log(&failed), "Start postgres"),
        "{}",
        log(&failed)
    );
    assert_eq!(Old::of(&wiki, &["db", "web"]), old);
    assert_eq!(wiki.containers(), ["db", "web"]);

    wiki.take("crashes");
    let deployed = wiki.deploy().await?;
    assert_eq!(deployed.status, "succeeded", "{}", log(&deployed));
    assert_eq!(wiki.runs("postgres"), Some(postgres));
    assert_eq!(wiki.containers(), ["postgres", "web"]);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_stopped_service_stays_stopped_when_its_deploy_fails(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let stop = deploys::start(&wiki.service().await?, Action::Stop, wiki.hub()).await?;
    assert_eq!(wiki.ended(stop.id).await?.status, "succeeded");
    let old = Old::of(&wiki, &["db", "web"]);

    for (step, says) in [
        ("^pull", "None of its containers runs."),
        (
            "^start next.*-web",
            "The version before it is in place again and stopped, as it was.",
        ),
    ] {
        wiki.put("fail", step);
        let failed = wiki.deploy().await?;
        assert_eq!(failed.status, "failed");
        assert!(log(&failed).contains(says), "{}", log(&failed));
        assert_eq!(Old::of(&wiki, &["db", "web"]), old);
        assert_eq!(wiki.service().await?.status, "stopped");
    }
    wiki.take("fail");
    assert_eq!(wiki.deploy().await?.status, "succeeded");
    assert!(wiki.runs("db").is_some() && wiki.runs("web").is_some());

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn an_old_container_that_does_not_come_back_is_told(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    wiki.image("web");
    wiki.put("fail", "^start");

    let failed = wiki.deploy().await?;

    assert_eq!(failed.status, "failed");
    let log = log(&failed);
    assert!(log.contains("web could not be started again: "), "{log}");
    assert_eq!(wiki.service().await?.status, "failed");
    assert_eq!(failed.changed, Some(true));
    assert!(
        rollbacks::current(&wiki.service().await?).await?.is_none(),
        "all is made anew next time"
    );
    until(async || Notification::query().exists().await).await?;
    let told = Notification::query()
        .first()
        .await?
        .and_then(|told| told.body)
        .unwrap_or_default();
    assert!(!told.contains("still runs"), "{told}");

    // The next one touches nothing, and doesn't call what is down running.
    wiki.put("fail", "^pull");
    let failed = wiki.deploy().await?;
    assert_eq!(failed.status, "failed");
    let log = failed.log.unwrap_or_default();
    assert!(log.contains("No container was touched."), "{log}");
    assert!(!log.contains("still runs"), "{log}");
    until(async || Ok(Notification::query().count().await? == 2)).await?;
    for told in Notification::query().get().await? {
        assert!(!told.body.unwrap_or_default().contains("still runs"));
    }

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn what_somebody_saves_during_a_rollback_stays(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    let (good, web) = wiki.release("one").await?;
    wiki.release("two").await?;
    let before = wiki.calls().len();
    wiki.put("hold", "^start next");
    let started = deploys::start_rollback(&wiki.service().await?, &good, wiki.hub()).await?;
    let rollback = started.expect("nothing else is going on");
    until(async || Ok(wiki.calls()[before..].iter().any(|call| call.starts_with("start next")))).await?;
    let mut service = wiki.service().await?;
    update!(service {
        env: Some("VERSION=his\n")
    })
    .await?;
    wiki.take("hold");

    let rollback = wiki.ended(rollback.id).await?;

    assert_eq!(rollback.status, "succeeded", "{}", log(&rollback));
    let said =
        "! Its Compose file or variables were changed while this ran, so those stay saved. Deploy to apply them.";
    assert!(log(&rollback).contains(said), "{}", log(&rollback));
    assert_eq!(wiki.runs("web"), Some(web));
    let service = wiki.service().await?;
    assert_eq!(service.variables()["VERSION"], "his");
    assert!(service.compose.starts_with("# two"));

    Ok(())
}

/// Puts a new runner on a row its runner let go, as whoever goes on with it does.
async fn taken_over(id: u64) -> laravel::Result<Deployment> {
    let mut deployment = Deployment::find_or_fail(id).await?;
    assert_eq!(deployment.status, "running");
    assert!(deployment.runner.is_none(), "let go");
    update!(deployment {
        runner: Some(operations::runner())
    })
    .await?;

    Ok(deployment)
}

#[laravel::test(app = crate::hub)]
async fn a_silent_machine_keeps_the_row_until_the_old_containers_run(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let old = Old::of(&wiki, &["db", "web"]);
    wiki.image("web");
    let before = wiki.calls().len();
    wiki.put("hold", "^start next");
    let deployment = deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub()).await?;
    until(async || Ok(wiki.calls()[before..].iter().any(|call| call.starts_with("start next")))).await?;
    wiki.put("fail", ".");
    wiki.take("hold");
    until(async || Ok(Deployment::find_or_fail(deployment.id).await?.runner.is_none())).await?;

    let mut row = taken_over(deployment.id).await?;
    let held = rollouts::held(&row).expect("the way back is on the row");
    assert_eq!(held.phase, Phase::Switch);
    assert_eq!(held.status, "running");
    let reason = held.reason.clone().expect("why it is undone");
    assert!(reason.starts_with("web could not be started"), "{reason}");
    assert_eq!(held.old.len(), 1, "{held:?}");
    assert!(
        log(&row).contains("does not answer. The hub goes on as soon as it does."),
        "{}",
        log(&row)
    );
    assert!(deploys::busy(&wiki.service().await?).await?);

    // It says so once, however often it is tried.
    let so_far = log(&row).to_owned();
    assert_eq!(rollouts::undo(&wiki.hub(), &mut row, so_far).await?, Way::LetGo);
    let mut row = taken_over(deployment.id).await?;
    assert_eq!(log(&row).matches("does not answer").count(), 1);
    wiki.take("fail");
    let so_far = log(&row).to_owned();
    assert_eq!(rollouts::undo(&wiki.hub(), &mut row, so_far).await?, Way::Ended);

    let ended = Deployment::find_or_fail(deployment.id).await?;
    assert_eq!(ended.status, "failed");
    assert!(log(&ended).contains(&reason), "{}", log(&ended));
    assert!(
        log(&ended).trim_end().ends_with("The version before it runs again."),
        "{}",
        log(&ended)
    );
    assert_eq!(Old::of(&wiki, &["db", "web"]), old);
    assert_eq!(wiki.service().await?.status, "running");

    Ok(())
}

/// Starts a deploy that fails, and answers once the hub has let go of its row.
async fn let_go(wiki: &Wiki) -> laravel::Result<Deployment> {
    let id = deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub())
        .await?
        .id;
    until(async || Ok(Deployment::find_or_fail(id).await?.runner.is_none())).await?;

    taken_over(id).await
}

#[laravel::test(app = crate::hub)]
async fn new_containers_nobody_can_look_at_are_not_proven(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let old = Old::of(&wiki, &["db", "web"]);
    wiki.image("db");
    let crashing = wiki.image("web");
    wiki.put("crashes", &crashing);
    let before = wiki.calls().len();
    wiki.put("hold", "^start next.*-web");
    let started = async || {
        Ok(wiki.calls()[before..]
            .iter()
            .any(|call| call.contains("-web") && call.starts_with("start")))
    };
    let deployment = deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub()).await?;
    until(started).await?;
    wiki.put("fail", "^ps");
    wiki.take("hold");
    until(async || Ok(Deployment::find_or_fail(deployment.id).await?.runner.is_none())).await?;

    let mut row = taken_over(deployment.id).await?;
    let held = rollouts::held(&row).expect("the way back is on the row");
    assert_eq!(held.phase, Phase::Switch, "{}", log(&row));
    let reason = held.reason.unwrap_or_default();
    assert!(
        reason.starts_with("Could not see whether the new containers stay up: "),
        "{reason}"
    );
    wiki.take("fail");
    let so_far = log(&row).to_owned();
    assert_eq!(rollouts::undo(&wiki.hub(), &mut row, so_far).await?, Way::Ended);

    assert_eq!(row.status, "failed");
    assert_eq!(Old::of(&wiki, &["db", "web"]), old);
    assert_eq!(wiki.containers(), ["db", "web"]);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_new_container_that_cannot_be_removed_never_shares_its_data(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let old = Old::of(&wiki, &["db", "web"]);
    let sick = wiki.image("db");
    wiki.put("sick", &sick);

    // It can be stopped, so the old one may run.
    wiki.put("fail", "^rm .*next");
    let failed = wiki.deploy().await?;
    assert_eq!(failed.status, "failed");
    let left = format!(
        "The version before it runs again. Not removed, but stopped: next.{}-db. The next deploy tries again.",
        wiki.service.app_name
    );
    assert!(log(&failed).trim_end().ends_with(&left), "{}", log(&failed));
    assert_eq!(Old::of(&wiki, &["db", "web"]), old);
    assert_eq!(wiki.about("next.db", "state").as_deref(), Some("stopped"));
    assert_eq!(wiki.about("next.db", "restart").as_deref(), Some("no"));
    assert_eq!(wiki.service().await?.status, "running");

    // It can't, so the old one waits.
    wiki.take("fail");
    wiki.put("hold", "^start next");
    let before = wiki.calls().len();
    let deployment = deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub()).await?;
    until(async || Ok(wiki.calls()[before..].iter().any(|call| call.starts_with("start next")))).await?;
    wiki.put("fail", "^rm .*next\n^stop next");
    wiki.take("hold");
    until(async || Ok(Deployment::find_or_fail(deployment.id).await?.runner.is_none())).await?;
    assert_eq!(wiki.about("next.db", "state").as_deref(), Some("running"));
    assert_eq!(wiki.about("db", "state").as_deref(), Some("stopped"));
    let mut row = taken_over(deployment.id).await?;
    assert!(log(&row).contains("db can't start again while next."), "{}", log(&row));
    wiki.take("fail");
    let so_far = log(&row).to_owned();
    assert_eq!(rollouts::undo(&wiki.hub(), &mut row, so_far).await?, Way::Ended);
    assert_eq!(Old::of(&wiki, &["db", "web"]), old);
    assert_eq!(wiki.containers(), ["db", "web"]);

    Ok(())
}

/// A new database that can't be removed, and starts beside the old one after a reboot.
async fn waits_until_the_new_one_can_go(wiki: &Wiki, refused: &str, policy_meanwhile: &str) -> laravel::Result<()> {
    let old = Old::of(wiki, &["db", "web"]);
    let sick = wiki.image("db");
    wiki.put("sick", &sick);
    wiki.put("fail", refused);

    let mut row = let_go(wiki).await?;
    // It runs, and nothing else runs on the data now. Of the two only the new one starts with the
    // machine, unless its engine can't be told.
    let mut waiting = Old::of(wiki, &["db", "web"]);
    assert_eq!(waiting.0[0][3].take().as_deref(), Some(policy_meanwhile));
    waiting.0[0][3].clone_from(&old.0[0][3]);
    assert_eq!(waiting, old);
    assert_eq!(wiki.about("next.db", "state").as_deref(), Some("stopped"));
    assert_eq!(wiki.about("next.db", "restart").as_deref(), Some("always"));
    assert!(
        log(&row).contains("is stopped but can't be removed. It would start beside "),
        "{}",
        log(&row)
    );
    let so_far = log(&row).to_owned();
    assert_eq!(rollouts::undo(&wiki.hub(), &mut row, so_far).await?, Way::LetGo);

    wiki.take("fail");
    let mut row = taken_over(row.id).await?;
    let so_far = log(&row).to_owned();
    assert_eq!(rollouts::undo(&wiki.hub(), &mut row, so_far).await?, Way::Ended);
    assert_eq!(row.status, "failed");
    assert_eq!(Old::of(wiki, &["db", "web"]), old);
    assert_eq!(wiki.containers(), ["db", "web"]);
    assert_eq!(wiki.service().await?.status, "running");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_new_container_that_would_start_with_the_machine_keeps_the_row(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    waits_until_the_new_one_can_go(&wiki, "^rm .*next\n^update --restart no next", "no").await
}

#[laravel::test(app = crate::on_an_old_podman)]
async fn an_old_podman_keeps_the_row_until_the_new_container_is_gone(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::on(&app, &wiki::old_podman()).await?;
    wiki.image("web");
    wiki.save_compose("one", &pair()).await?;
    assert_eq!(wiki.deploy().await?.status, "succeeded");
    waits_until_the_new_one_can_go(&wiki, "^rm .*next", "always").await?;

    // Made and never started is enough there.
    let old = Old::of(&wiki, &["db", "web"]);
    wiki.image("db");
    wiki.image("web");
    wiki.put("fail", "^create .*-web\n^rm ");
    let mut row = let_go(&wiki).await?;
    assert_eq!(rollouts::held(&row).map(|held| held.phase), Some(Phase::Prepare));
    assert_eq!(wiki.about("next.db", "restart").as_deref(), Some("always"));
    assert_eq!(Old::of(&wiki, &["db", "web"]), old);
    let said = "! Podman 4.9 can't change how a container restarts";
    assert!(place(log(&row), said) < place(log(&row), "Create db"), "{}", log(&row));
    wiki.take("fail");
    let so_far = log(&row).to_owned();
    assert_eq!(rollouts::undo(&wiki.hub(), &mut row, so_far).await?, Way::Ended);
    assert!(
        log(&row).trim_end().ends_with("what ran before still runs."),
        "{}",
        log(&row)
    );
    assert!(log(&row).contains("web could not be created"), "{}", log(&row));
    assert_eq!(wiki.containers(), ["db", "web"]);
    assert_eq!(wiki.service().await?.status, "running");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_first_container_that_cannot_be_stopped_keeps_the_row(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    wiki.save_compose("one", &format!("{DB}{VOLUMES}")).await?;
    let sick = wiki.image("db");
    wiki.put("sick", &sick);
    wiki.put("fail", "^rm .*next\n^stop next");

    let mut row = let_go(&wiki).await?;

    assert_eq!(rollouts::held(&row).map(|held| held.phase), Some(Phase::Switch));
    assert!(
        log(&row).contains("-db still runs and can't be stopped."),
        "{}",
        log(&row)
    );
    wiki.take("fail");
    let so_far = log(&row).to_owned();
    assert_eq!(rollouts::undo(&wiki.hub(), &mut row, so_far).await?, Way::Ended);
    assert_eq!(row.status, "failed");
    assert!(wiki.containers().is_empty());

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn an_old_container_that_starts_again_is_stopped_before_the_new_one_starts(
    app: Application,
) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    wiki.image("db");
    let before = wiki.calls().len();
    wiki.put("hold", "^stop");
    let deployment = deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub()).await?;
    until(async || Ok(wiki.calls()[before..].iter().any(|call| call.starts_with("stop")))).await?;
    // Its machine restarts right after the stop.
    wiki.put("hold", "^ps");
    until(async || Ok(wiki.about("db", "state").as_deref() == Some("stopped"))).await?;
    std::fs::write(wiki.path("db").join("state"), "running\n")?;
    wiki.take("hold");

    let deployed = wiki.ended(deployment.id).await?;

    assert_eq!(deployed.status, "succeeded", "{}", log(&deployed));
    let calls = wiki.calls().split_off(before);
    let start = calls.iter().position(|call| call.starts_with("start next.")).unwrap();
    let is_stop = |call: &&String| **call == format!("stop {}-db", wiki.service.app_name);
    assert_eq!(calls[..start].iter().filter(is_stop).count(), 2, "{calls:#?}");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_new_container_never_starts_beside_one_that_does_not_stop(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let old = Old::of(&wiki, &["db", "web"]);
    wiki.put("restless", &wiki.runs("db").expect("it runs"));
    wiki.image("db");
    let before = wiki.calls().len();

    let failed = wiki.deploy().await?;

    assert_eq!(failed.status, "failed");
    assert!(
        log(&failed).contains("-db keeps starting again and could not be stopped"),
        "{}",
        log(&failed)
    );
    assert!(!wiki.calls()[before..].iter().any(|call| call.starts_with("start next")));
    assert_eq!(Old::of(&wiki, &["db", "web"]), old);
    assert_eq!(wiki.containers(), ["db", "web"]);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn an_old_container_that_falls_once_it_is_back_is_told(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let before = wiki.runs("db").expect("it runs");
    let sick = wiki.image("db");
    wiki.put("sick", &sick);
    // The new version changed its data.
    wiki.put("crashes", &before);

    let failed = wiki.deploy().await?;

    assert_eq!(failed.status, "failed");
    let said = "✗ db turned unhealthy. The version before it is not back: db was started again and doesn't stay up: it \
                exited with code 2";
    assert!(log(&failed).contains(said), "{}", log(&failed));
    assert!(wiki.runs("web").is_some());
    assert_eq!(wiki.service().await?.status, "failed");
    assert_eq!(failed.changed, Some(true));
    until(async || Notification::query().exists().await).await?;
    let told = Notification::query().first().await?.and_then(|told| told.body);
    assert!(!told.unwrap_or_default().contains("still runs"));

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn an_old_server_that_ends_once_it_is_back_is_told(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    let before = wiki.image("web");
    let server = "  web:\n    image: APP-web:latest\n    restart: on-failure\n    ports: ['8080:80']\n    volumes: \
                  ['data:/d']\n";
    wiki.save_compose("one", &format!("{server}{VOLUMES}")).await?;
    assert_eq!(wiki.deploy().await?.status, "succeeded");
    let crashing = wiki.image("web");
    wiki.put("crashes", &crashing);
    wiki.put("ends", &before);

    let failed = wiki.deploy().await?;

    assert_eq!(failed.status, "failed");
    let said = "The version before it is not back: web was started again and doesn't stay up: it ended by itself, and it \
                publishes a port, so it should keep running.";
    assert!(log(&failed).contains(said), "{}", log(&failed));
    assert_eq!(wiki.service().await?.status, "failed");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_deploy_that_only_made_containers_ends_when_its_machine_goes_silent(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let old = Old::of(&wiki, &["db", "web"]);
    wiki.image("db");
    wiki.image("web");
    let before = wiki.calls().len();
    wiki.put("hold", "^create .*-web");
    let deployment = deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub()).await?;
    until(async || {
        let made = |call: &String| call.starts_with("create --name next.") && call.contains("-web");
        Ok(wiki.calls()[before..].iter().any(made))
    })
    .await?;
    wiki.put("fail", ".");
    wiki.take("hold");

    let ended = wiki.ended(deployment.id).await?;

    assert_eq!(ended.status, "failed");
    assert!(ended.held.is_none());
    let log = log(&ended);
    assert!(
        log.contains("! The next deploy removes the containers this one made: "),
        "{log}"
    );
    assert!(log.trim_end().ends_with("what ran before still runs."), "{log}");
    let service = wiki.service().await?;
    assert_eq!(service.status, "running");
    assert!(!deploys::busy(&service).await?);
    wiki.take("fail");
    assert_eq!(Old::of(&wiki, &["db", "web"]), old);
    assert_eq!(wiki.deploy().await?.status, "succeeded");
    assert_eq!(wiki.containers(), ["db", "web"]);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn an_old_container_that_lost_its_restart_policy_is_told(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let sick = wiki.image("db");
    wiki.put("sick", &sick);
    wiki.put("fail", "^update --restart always wiki");

    let failed = wiki.deploy().await?;

    let said = "The version before it runs again, but db does not start with the machine any more: ";
    assert!(log(&failed).contains(said), "{}", log(&failed));
    assert_eq!(wiki.service().await?.status, "failed");

    // The next one makes it anew, with its policy.
    wiki.take("fail");
    wiki.take("sick");
    wiki.put("image-db", &wiki.runs("db").expect("it runs"));
    assert_eq!(wiki.deploy().await?.status, "succeeded");
    assert_eq!(wiki.about("db", "restart").as_deref(), Some("always"));

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_paused_container_is_paused_again(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    std::fs::write(wiki.path("db").join("state"), "paused\n")?;
    let old = Old::of(&wiki, &["db", "web"]);
    let sick = wiki.image("db");
    wiki.put("sick", &sick);

    let failed = wiki.deploy().await?;

    assert_eq!(failed.status, "failed");
    assert_eq!(Old::of(&wiki, &["db", "web"]), old, "{}", log(&failed));
    assert!(log(&failed).contains("▸ Pause the old db again"), "{}", log(&failed));

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_job_that_only_unchanged_services_wait_for_can_fail_a_deploy(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    let compose = "  seed:\n    image: APP-seed:1\n    restart: 'no'\n  web:\n    image: APP-web:latest\n    depends_on: \
                   {seed: {condition: service_completed_successfully}}\n";
    wiki.image("web");
    let good = wiki.image("seed");
    wiki.put("ends", &good);
    wiki.save_compose("one", compose).await?;
    let first = wiki.deploy().await?;
    assert_eq!(first.status, "succeeded", "{}", log(&first));
    let old = Old::of(&wiki, &["seed", "web"]);

    let broken = wiki.image("seed");
    wiki.put("crashes", &broken);
    let failed = wiki.deploy().await?;
    assert_eq!(failed.status, "failed", "{}", log(&failed));
    assert!(log(&failed).contains("web is unchanged and keeps running"));
    assert!(log(&failed).contains("✗ seed exited with code 2"), "{}", log(&failed));
    assert_eq!(Old::of(&wiki, &["seed", "web"]), old);

    let better = wiki.image("seed");
    wiki.put("ends", &better);
    let deployed = wiki.deploy().await?;
    assert_eq!(deployed.status, "succeeded", "{}", log(&deployed));
    assert_eq!(wiki.about("seed", "image"), Some(better));

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_cleanup_whose_row_was_taken_over_leaves_the_successors_container(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    wiki.image("db");
    wiki.image("web");
    let before = wiki.calls().len();
    wiki.put("fail", "^create .*-web");
    wiki.put("hold", "^rm ");
    let deployment = deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub()).await?;
    until(async || Ok(wiki.calls()[before..].iter().any(|call| call.starts_with("rm ")))).await?;

    // Another process undid it meanwhile, and the next deploy made its own.
    update!(Deployment::query().filter(Deployment::id.eq(deployment.id)) {
        runner: Some("web-of-before/1")
    })
    .await?;
    std::fs::write(wiki.path("next.db").join("id"), "of the next deploy\n")?;
    wiki.take("hold");
    wiki.take("fail");
    let done = wiki.calls().len();
    laravel::task::sleep(Duration::from_millis(300)).await;

    assert_eq!(wiki.calls().len(), done, "it asked for nothing more");
    assert_eq!(wiki.containers(), ["db", "next.db", "web"]);
    assert!(Deployment::find_or_fail(deployment.id).await?.held.is_some());

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_cancel_during_the_last_pull_of_a_deploy_that_changes_nothing_counts(
    app: Application,
) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let old = Old::of(&wiki, &["db", "web"]);
    let before = wiki.calls().len();
    wiki.put("hold", "^pull .*-web");
    let mut deployment = deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub()).await?;
    let is_last = |call: &String| call.starts_with("pull") && call.contains("-web");
    until(async || Ok(wiki.calls()[before..].iter().any(is_last))).await?;
    assert_eq!(deploys::cancel(&mut deployment).await?, deploys::Cancellation::Asked);
    wiki.take("hold");

    let ended = wiki.ended(deployment.id).await?;

    assert_eq!(ended.status, "cancelled", "{}", log(&ended));
    assert_eq!(Old::of(&wiki, &["db", "web"]), old);
    assert_eq!(wiki.service().await?.status, "running");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_removal_that_was_given_up_closes_nobodys_files(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let before = wiki.calls().len();
    wiki.put("hold", "^ps");
    let removal = deploys::start(&wiki.service().await?, Action::Remove { volumes: true }, wiki.hub()).await?;
    until(async || Ok(wiki.calls()[before..].iter().any(|call| call.starts_with("ps")))).await?;
    update!(Deployment::query().filter(Deployment::id.eq(removal.id)) {
        runner: Some("web-of-before/1")
    })
    .await?;
    wiki.take("hold");
    laravel::task::sleep(Duration::from_millis(500)).await;

    let calls = wiki.calls().split_off(before);
    assert!(!calls.iter().any(|call| call.contains("rizzy.helper")), "{calls:#?}");
    assert_eq!(wiki.containers(), ["db", "web"]);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_volume_known_by_its_id_is_shared_like_any_other(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    let volume = "ab".repeat(32);
    let of = |name: &str| {
        format!(
            "  {name}:\n    image: APP-{name}:1\n    volumes: ['{volume}:/d']\nvolumes: {{{volume}: {{external: true}}}}\n"
        )
    };
    wiki.save_compose("one", &of("db")).await?;
    let first = wiki.deploy().await?;
    assert_eq!(first.status, "succeeded", "{}", log(&first));
    wiki.save_compose("two", &of("postgres")).await?;

    let deployed = wiki.deploy().await?;

    let log = log(&deployed);
    assert_eq!(deployed.status, "succeeded", "{log}");
    assert!(place(log, "Stop the old db") < place(log, "Start postgres"), "{log}");
    assert!(!log.contains("unnamed volume"), "postgres goes on with it: {log}");
    // The name says nothing of the service, so it stands with what the whole machine was asked.
    let calls = std::fs::read_to_string(wiki.dir.with_file_name("calls"))?;
    assert!(
        calls.contains(&format!("rizzy.helper={volume}")),
        "files that are open on it are closed: {calls}"
    );

    Ok(())
}

/// Another service's backup may be copying a volume that both have.
#[laravel::test(app = crate::hub)]
async fn a_deploy_closes_files_on_a_shared_volume_and_not_the_hubs_own_work(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    let volume = format!("files-{}_media", hub_ops::hex(4));
    let films = format!(
        "  db:\n    image: APP-db:1\n    volumes: ['media:/d']\nvolumes: {{media: {{external: true, name: {volume}}}}}\n"
    );
    wiki.save_compose("one", &films).await?;
    let first = wiki.deploy().await?;
    assert_eq!(first.status, "succeeded", "{}", log(&first));
    let helpers = wiki.dir.with_file_name("helpers").join(&volume);
    std::fs::create_dir_all(&helpers)?;
    for name in ["files", "volume", "work"] {
        std::fs::write(helpers.join(format!("rizzy-hub-{name}-0123456789abcdef")), "")?;
    }
    wiki.image("db");

    let deployed = wiki.deploy().await?;

    assert_eq!(deployed.status, "succeeded", "{}", log(&deployed));
    let left: Vec<_> = std::fs::read_dir(&helpers)?
        .map(|helper| helper.unwrap().file_name())
        .collect();
    assert_eq!(left, ["rizzy-hub-work-0123456789abcdef"]);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_new_container_that_vanishes_is_no_success(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let old = Old::of(&wiki, &["db", "web"]);

    // Before it is proven...
    wiki.image("web");
    let before = wiki.calls().len();
    wiki.put("hold", "^start next");
    let deployment = deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub()).await?;
    until(async || Ok(wiki.calls()[before..].iter().any(|call| call.starts_with("start next")))).await?;
    wiki.put("hold", "^ps");
    until(async || Ok(wiki.runs("next.web").is_some())).await?;
    wiki.forget("next.web");
    wiki.take("hold");
    let failed = wiki.ended(deployment.id).await?;
    assert_eq!(failed.status, "failed", "{}", log(&failed));
    assert!(
        log(&failed).contains("web doesn't stay up: it is gone."),
        "{}",
        log(&failed)
    );
    assert_eq!(Old::of(&wiki, &["db", "web"]), old);

    // ...and after, while the old one is still there.
    wiki.put("fail", "^rm .*volumes wiki");
    let mut row = let_go(&wiki).await?;
    assert_eq!(
        rollouts::held(&row).map(|held| held.phase),
        Some(Phase::Commit),
        "{}",
        log(&row)
    );
    wiki.take("fail");
    wiki.forget("next.web");
    let so_far = log(&row).to_owned();
    assert_eq!(rollouts::settle(&wiki.hub(), &mut row, so_far).await?, Way::Ended);
    assert_eq!(row.status, "failed");
    let said = "✗ The new container of web is gone from the machine. The old web runs again. Deploy it again.";
    assert!(log(&row).contains(said), "{}", log(&row));
    assert_eq!(Old::of(&wiki, &["db", "web"]), old);
    assert_eq!(wiki.service().await?.status, "failed");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn what_goes_back_to_the_old_containers_saves_nothing(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    let (good, _) = wiki.release("one").await?;
    wiki.release("two").await?;
    let vanishes = async |id: u64| -> laravel::Result<Deployment> {
        until(async || Ok(Deployment::find_or_fail(id).await?.runner.is_none())).await?;
        let mut row = taken_over(id).await?;
        assert_eq!(rollouts::held(&row).map(|held| held.phase), Some(Phase::Commit));
        Ok({
            wiki.take("fail");
            wiki.forget("next.web");
            let so_far = log(&row).to_owned();
            assert_eq!(rollouts::settle(&wiki.hub(), &mut row, so_far).await?, Way::Ended);
            assert_eq!(row.status, "failed", "{}", log(&row));
            row
        })
    };

    // The machine goes silent between the proof and the commit's first look.
    let before = wiki.calls().len();
    wiki.put("hold", "^start next.*-web");
    let started = deploys::start_rollback(&wiki.service().await?, &good, wiki.hub()).await?;
    let rollback = started.expect("nothing else is going on");
    until(async || {
        Ok(wiki.calls()[before..]
            .iter()
            .any(|call| call.contains("start next") && call.contains("-web")))
    })
    .await?;
    let held_back = wiki.calls().len();
    wiki.put("hold", "^ps");
    until(async || Ok(wiki.calls()[held_back..].iter().any(|call| call.starts_with("ps")))).await?;
    wiki.put("fail", "^inspect\n^rm");
    wiki.take("hold");
    let row = vanishes(rollback.id).await?;
    assert!(
        log(&row).contains("The old web still runs. Deploy it again."),
        "{}",
        log(&row)
    );
    let service = wiki.service().await?;
    assert!(service.compose.starts_with("# two"), "{}", service.compose);
    assert_eq!(service.variables()["VERSION"], "two");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_redeploy_replaces_what_crashes_or_is_unwell(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let web = wiki.about("web", "id");
    std::fs::write(wiki.path("web").join("state"), "exited\n")?;

    let deployed = wiki.deploy().await?;

    assert_eq!(deployed.status, "succeeded", "{}", log(&deployed));
    assert!(log(&deployed).contains("db is unchanged and keeps running"));
    assert_ne!(wiki.about("web", "id"), web);
    assert!(wiki.runs("web").is_some());

    let db = wiki.runs("db").expect("it runs");
    wiki.put("sick", &db);
    let failed = wiki.deploy().await?;
    assert_eq!(failed.status, "failed", "{}", log(&failed));
    assert!(log(&failed).contains("✗ db turned unhealthy."), "{}", log(&failed));

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn the_only_container_of_a_service_is_never_a_leftover(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let web = wiki.about("web", "id");
    let mut deployment = wiki.latest().await?;
    update!(deployment {
        containers: None::<String>
    })
    .await?;
    std::fs::rename(wiki.path("web"), wiki.path("next.web"))?;
    wiki.put("fail", "^pull");

    assert_eq!(wiki.deploy().await?.status, "failed");

    assert_eq!(wiki.containers(), ["db", "web"]);
    assert_eq!(wiki.about("web", "id"), web);
    assert!(wiki.runs("web").is_some());

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_commit_is_finished_from_the_row_alone(app: Application) -> laravel::Result<()> {
    for cut in ["^rm .*volumes wiki", "^rename"] {
        let wiki = installed(&app).await?;
        let web = wiki.image("web");
        let deployment = {
            wiki.put("fail", cut);
            deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub()).await?
        };
        until(async || Ok(Deployment::find_or_fail(deployment.id).await?.runner.is_none())).await?;

        let mut row = taken_over(deployment.id).await?;
        let held = rollouts::held(&row).expect("the rest is on the row");
        assert_eq!(held.phase, Phase::Commit, "{}", log(&row));
        assert_eq!(
            wiki.about("next.web", "state").as_deref(),
            Some("running"),
            "it serves meanwhile"
        );
        assert!(
            log(&row).contains("did not let the hub finish this. It tries again."),
            "{}",
            log(&row)
        );
        wiki.take("fail");
        let so_far = log(&row).to_owned();
        assert_eq!(
            rollouts::settle(&wiki.hub(), &mut row, so_far).await?,
            Way::Ended,
            "{cut}"
        );

        let ended = Deployment::find_or_fail(deployment.id).await?;
        assert_eq!(ended.status, "succeeded");
        assert!(ended.held.is_none());
        assert_eq!(wiki.runs("web"), Some(web));
        assert_eq!(wiki.containers(), ["db", "web"]);
        assert_eq!(wiki.service().await?.status, "running");
        wiki.removed().await?;
    }

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn leftovers_go_and_the_version_in_service_gets_its_name(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let current = rollbacks::current(&wiki.service().await?)
        .await?
        .expect("it was deployed");
    let web = wiki.about("web", "id").unwrap();
    let container = |name: &str, id: &str| Existing {
        name: name.into(),
        id: id.into(),
        ..Existing::default()
    };
    let found = [
        container("wiki-db", "a"),
        container("next.wiki-web", &web),
        container("next.wiki-db", "b"),
        container("try.wiki-web", "c"),
    ];

    let left = rollouts::leftovers(&found, Some(&current));
    let of = |id: &str, name: &str| (id.to_owned(), name.to_owned());
    assert_eq!(left.remove, [of("b", "next.wiki-db"), of("c", "try.wiki-web")]);
    assert_eq!(left.rename, [(web, "wiki-web".to_owned())]);
    assert_eq!(rollouts::leftovers(&found, None).remove.len(), 3);

    // A container somebody's cut-off deploy left is in nobody's way.
    let machine = wiki.hub().containers().clone();
    let name = format!("next.{}-web", wiki.service.app_name);
    let label = format!("rizzy.stack={}", wiki.service.app_name);
    let args = [
        "create",
        "--name",
        &name,
        "--label",
        &label,
        "--label",
        "rizzy.service=web",
        "x",
    ];
    machine
        .step(&hub_ops::Step {
            title: "left".into(),
            args: args.map(str::to_owned).to_vec(),
            env: Vec::new(),
            timeout: Duration::from_secs(5),
            may_fail: false,
            wait: None,
        })
        .await
        .unwrap();
    assert_eq!(wiki.containers(), ["db", "next.web", "web"]);
    let again = wiki.deploy().await?;
    assert_eq!(again.status, "succeeded", "{}", log(&again));
    assert_eq!(wiki.containers(), ["db", "web"]);

    Ok(())
}

/// A service that shares nothing with its old container, and one whose data stays when it does.
const ALONE: &str = "  web:\n    image: APP-web:latest\n";
const CHECK: &str = "    healthcheck: {test: [CMD, 'true']}\n";

/// The service with this Compose file, deployed once.
async fn deployed(app: &Application, compose: &str) -> laravel::Result<Wiki> {
    let wiki = Wiki::new(app).await?;
    wiki.image("web");
    wiki.save_compose("one", compose).await?;
    let first = wiki.deploy().await?;
    assert_eq!(first.status, "succeeded", "{}", log(&first));

    Ok(wiki)
}

async fn told() -> laravel::Result<String> {
    until(async || Notification::query().exists().await).await?;
    let told = Notification::query().order_by(Notification::id.desc()).first().await?;

    Ok(told.and_then(|told| told.body).unwrap_or_default())
}

#[laravel::test(app = crate::hub)]
async fn a_healthy_version_takes_over_beside_the_old_one(app: Application) -> laravel::Result<()> {
    let wiki = deployed(&app, &format!("{DB}{ALONE}{CHECK}{VOLUMES}")).await?;
    let before = wiki.calls().len();
    let web = wiki.image("web");
    wiki.put("slow", &web);
    let deployment = deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub()).await?;
    // An interval and a timeout of a second, and the engine's three retries.
    wiki.until_said(deployment.id, "▸ web: waiting to be healthy, 38 s at most")
        .await?;

    assert!(wiki.runs("web").is_some(), "the old one goes on");
    assert_eq!(wiki.about("web", "starts").as_deref(), Some("x"));
    let question = format!("inspect --type container next.{}-web", wiki.service.app_name);
    until(async || Ok(wiki.calls()[before..].iter().filter(|call| **call == question).count() >= 2)).await?;
    wiki.take("slow");
    let healthy_from = wiki.calls().len();
    let deployed = wiki.ended(deployment.id).await?;

    assert_eq!(deployed.status, "succeeded", "{}", log(&deployed));
    assert_eq!(wiki.runs("web"), Some(web));
    let calls = wiki.calls().split_off(before);
    let app_name = &wiki.service.app_name;
    let start = format!("start next.{app_name}-web");
    assert_eq!(calls.iter().filter(|call| **call == start).count(), 1);
    assert!(!calls.iter().any(|call| call.contains(" try.")), "{calls:#?}");
    assert!(!calls.iter().any(|call| call.starts_with("stop")), "{calls:#?}");
    let removed = calls
        .iter()
        .position(|call| *call == format!("rm --force --volumes {app_name}-web"));
    // The one right after the `create` proves nothing.
    let asked = |calls: &[String]| calls.iter().filter(|call| **call == question).count();
    let started = calls.iter().position(|call| *call == start).unwrap();
    let (healthy_from, removed) = (healthy_from - before, removed.expect("it went"));
    assert!(asked(&calls[started..healthy_from]) > 0, "{calls:#?}");
    assert!(asked(&calls[healthy_from..removed]) > 0, "{calls:#?}");
    let log = log(&deployed);
    let beside = "  web runs beside the old one until the deploy is through. Its neighbours can reach either.";
    assert!(place(log, beside) < place(log, "▸ Start web"), "{log}");
    assert!(!log.contains("was down for"), "{log}");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn an_unhealthy_version_beside_the_old_one_goes(app: Application) -> laravel::Result<()> {
    let wiki = deployed(&app, &format!("{ALONE}{CHECK}")).await?;
    let old = Old::of(&wiki, &["web"]);
    let sick = wiki.image("web");
    wiki.put("sick", &sick);

    let failed = wiki.deploy().await?;

    let log = log(&failed);
    assert_eq!(failed.status, "failed", "{log}");
    assert!(
        log.trim_end()
            .ends_with("✗ web turned unhealthy. The version before it never stopped."),
        "{log}"
    );
    assert!(log.contains("▸ Remove the new containers"), "{log}");
    assert!(
        !log.contains("runs beside the old one"),
        "nobody asks for it by name: {log}"
    );
    assert_eq!(Old::of(&wiki, &["web"]), old);
    assert_eq!(wiki.about("web", "starts").as_deref(), Some("x"));
    assert_eq!(wiki.containers(), ["web"]);
    assert_eq!(wiki.service().await?.status, "running");
    let told = told().await?;
    assert!(told.ends_with("The version before it still runs."), "{told}");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn an_images_own_check_is_the_proof(app: Application) -> laravel::Result<()> {
    let wiki = deployed(&app, &format!("{ALONE}    ports: ['8080:80']\n")).await?;
    let old = Old::of(&wiki, &["web"]);
    let web = wiki.image("web");
    wiki.put("checks", &web);
    wiki.put("sick", &web);

    let failed = wiki.deploy().await?;

    assert_eq!(failed.status, "failed", "{}", log(&failed));
    assert!(log(&failed).contains("✗ web turned unhealthy."), "{}", log(&failed));
    assert_eq!(Old::of(&wiki, &["web"]), old);

    wiki.take("sick");
    let deployed = wiki.deploy().await?;
    assert_eq!(deployed.status, "succeeded", "{}", log(&deployed));
    let log = log(&deployed);
    assert!(log.contains("▸ web: waiting to be healthy, 38 s at most"), "{log}");
    assert!(log.contains(" s at most, until it was healthy"), "{log}");
    assert!(!log.contains("▸ Watch"), "{log}");
    assert_eq!(wiki.runs("web"), Some(web));

    Ok(())
}

/// Until now such a check held up nothing.
#[laravel::test(app = crate::hub)]
async fn a_check_of_the_image_that_never_passes_names_the_way_out(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    let before = wiki.image("web");
    wiki.put("checks", &before);
    let compose = format!("{ALONE}    ports: ['8080:80']\n");
    wiki.save_compose("one", &compose).await?;
    assert_eq!(wiki.deploy().await?.status, "succeeded");
    let old = Old::of(&wiki, &["web"]);
    let web = wiki.image("web");
    let both = format!("{before}\n{web}");
    wiki.put("checks", &both);
    wiki.put("sick", &both);

    let failed = wiki.deploy().await?;

    assert_eq!(failed.status, "failed");
    let said = "✗ web turned unhealthy. This check comes from its image. Write your own for web under healthcheck in the \
                Compose file, or switch it off there with disable: true. The version before it runs again.";
    assert!(log(&failed).contains(said), "{}", log(&failed));
    assert_eq!(Old::of(&wiki, &["web"]), old);

    wiki.save_compose("two", &format!("{compose}    healthcheck: {{disable: true}}\n"))
        .await?;
    let calls = wiki.calls().len();
    let deployed = wiki.deploy().await?;
    assert_eq!(deployed.status, "succeeded", "{}", log(&deployed));
    let made = |call: &String| call.starts_with("create") && call.contains("--no-healthcheck");
    assert!(wiki.calls()[calls..].iter().any(made));
    assert_eq!(wiki.runs("web"), Some(web));

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn an_images_check_says_nothing_about_a_job(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    let web = wiki.image("web");
    wiki.put("checks", &web);
    wiki.put("ends", &web);
    wiki.save_compose("one", &format!("{ALONE}    restart: 'no'\n")).await?;

    let deployed = wiki.deploy().await?;

    assert_eq!(deployed.status, "succeeded", "{}", log(&deployed));
    assert!(!log(&deployed).contains("healthy"), "{}", log(&deployed));
    assert!(log(&deployed).contains("▸ Watch web for 0 s\n"), "{}", log(&deployed));

    // One that still works when the deploy ends is not cut short by it, on a first deploy or later.
    let wiki = Wiki::new(&app).await?;
    wiki.save_compose("one", &format!("{ALONE}    restart: 'no'\n")).await?;
    for _ in 0..2 {
        let web = wiki.image("web");
        wiki.put("checks", &web);
        wiki.put("sick", &web);

        let deployed = wiki.deploy().await?;

        assert_eq!(deployed.status, "succeeded", "{}", log(&deployed));
        assert_eq!(wiki.runs("web"), Some(web), "{}", log(&deployed));
    }

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn without_a_check_the_log_says_what_the_hub_can_tell(app: Application) -> laravel::Result<()> {
    let worker = "  worker:\n    image: APP-worker:1\n";
    let seed = "  seed:\n    image: APP-seed:1\n    restart: 'no'\n";
    for (compose, watches, tells) in [
        (
            ALONE.to_owned(),
            "▸ Watch web for 0 s: it has no health check\n",
            Some("  Without a health check the hub can only tell that it started, not that it works.\n"),
        ),
        (
            format!("{ALONE}{worker}"),
            "▸ Watch web and worker for 0 s: they have no health check\n",
            Some("  Without a health check the hub can only tell that they started, not that they work.\n"),
        ),
        (format!("{ALONE}{CHECK}{seed}"), "▸ Watch seed for 0 s\n", None),
        (format!("{ALONE}{CHECK}"), "", None),
    ] {
        let wiki = Wiki::new(&app).await?;
        wiki.save_compose("one", &compose).await?;
        let deployed = wiki.deploy().await?;

        let log = log(&deployed);
        assert_eq!(deployed.status, "succeeded", "{log}");
        assert!(log.contains(watches), "{watches}{log}");
        assert_eq!(log.contains("▸ Watch"), !watches.is_empty(), "{log}");
        assert_eq!(log.contains("Without a health check"), tells.is_some(), "{log}");
        assert!(tells.is_none_or(|tells| log.contains(tells)), "{log}");
    }

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn one_part_that_fails_takes_the_others_back(app: Application) -> laravel::Result<()> {
    let web = format!("{ALONE}    ports: ['8080:80']\n");
    let wiki = deployed(&app, &format!("{web}{DB}{VOLUMES}")).await?;
    let old = Old::of(&wiki, &["db", "web"]);
    wiki.image("web");
    let sick = wiki.image("db");
    wiki.put("sick", &sick);

    let failed = wiki.deploy().await?;

    assert_eq!(failed.status, "failed");
    let log = log(&failed);
    assert!(
        place(log, "▸ Start web") < place(log, "✗ db turned unhealthy."),
        "{log}"
    );
    assert_eq!(Old::of(&wiki, &["db", "web"]), old, "{log}");
    assert_eq!(wiki.containers(), ["db", "web"]);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn one_exit_brings_the_old_one_back(app: Application) -> laravel::Result<()> {
    let db = DB.replace(CHECK, "");
    let wiki = deployed(&app, &format!("{db}{ALONE}    ports: ['8080:80']\n{VOLUMES}")).await?;
    let old = Old::of(&wiki, &["db", "web"]);
    // It runs whenever somebody looks, and only the count says that it didn't all the while.
    let twice = wiki.image("web");
    wiki.put("loops", &twice);

    let failed = wiki.deploy().await?;

    assert_eq!(failed.status, "failed", "{}", log(&failed));
    let said = "  Without a health check it has to run on from its first start. An app that starts more than once needs \
                one: the hub then waits until it is healthy.";
    assert!(log(&failed).contains(said), "{}", log(&failed));
    assert!(
        log(&failed).contains("✗ web doesn't stay up: it was started again "),
        "{}",
        log(&failed)
    );
    assert_eq!(Old::of(&wiki, &["db", "web"]), old);

    // It may have been waiting for the database that was exchanged just before it.
    wiki.image("db");
    let deployed = wiki.deploy().await?;
    assert_eq!(deployed.status, "succeeded", "{}", log(&deployed));
    assert_eq!(wiki.runs("web"), Some(twice));

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn one_that_ends_at_once_is_found_before_the_next_one_stops(app: Application) -> laravel::Result<()> {
    let web = format!("{ALONE}    ports: ['8080:80']\n");
    let compose = format!("{web}{DB}{VOLUMES}");
    let wiki = deployed(&app, &compose).await?;
    let old = Old::of(&wiki, &["db", "web"]);
    let broken = wiki.image("web");
    wiki.put("crashes", &broken);
    wiki.image("db");
    let stops_db = format!("stop {}-db", wiki.service.app_name);
    let before = wiki.calls().len();

    let failed = wiki.deploy().await?;

    assert_eq!(failed.status, "failed");
    assert!(!wiki.calls()[before..].contains(&stops_db), "{}", log(&failed));
    assert!(log(&failed).contains("✗ web doesn't stay up"), "{}", log(&failed));
    assert_eq!(Old::of(&wiki, &["db", "web"]), old);

    // It may be waiting for one that is new in the file and starts after it.
    let with_a_cache = format!("{web}{DB}  cache:\n    image: APP-cache:1\n{VOLUMES}");
    wiki.save_compose("two", &with_a_cache).await?;
    let before = wiki.calls().len();
    let failed = wiki.deploy().await?;
    assert_eq!(failed.status, "failed");
    let log = log(&failed);
    assert_eq!(log.matches("▸ Watch").count(), 1, "{log}");
    assert!(
        place(log, "▸ Start cache") < place(log, "▸ Watch web and cache"),
        "{log}"
    );
    assert!(wiki.calls()[before..].contains(&stops_db), "{log}");
    assert_eq!(Old::of(&wiki, &["db", "web"]), old);
    assert_eq!(wiki.containers(), ["db", "web"]);

    Ok(())
}

/// A job, a web server that starts after it, and a worker that needs its result and doesn't say so.
#[laravel::test(app = crate::hub)]
async fn a_service_may_exit_until_a_job_beside_it_is_through(app: Application) -> laravel::Result<()> {
    let worker = "  worker:\n    image: APP-worker:1\n";
    let migrate = "  migrate:\n    image: APP-migrate:1\n    restart: 'no'\n";
    let web = format!(
        "{ALONE}{CHECK}    ports: ['8080:80']\n    depends_on: {{migrate: {{condition: service_completed_successfully}}}}\n"
    );
    for compose in [format!("{worker}{migrate}{web}"), format!("{migrate}{worker}{web}")] {
        let wiki = Wiki::new(&app).await?;
        let done = wiki.image("migrate");
        wiki.put("ends", &done);
        wiki.image("worker");
        wiki.image("web");
        wiki.save_compose("one", &compose).await?;
        let first = wiki.deploy().await?;
        assert_eq!(first.status, "succeeded", "{}", log(&first));

        wiki.image("migrate");
        wiki.image("web");
        let worker = wiki.image("worker");
        wiki.put("crashes", &worker);
        let deployment = deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub()).await?;
        wiki.until_said(deployment.id, "▸ migrate: waiting to finish").await?;
        let so_far = Deployment::find_or_fail(deployment.id).await?;
        assert!(!log(&so_far).contains("▸ Watch"), "{}", log(&so_far));
        // It runs from now on, and its count tells that it didn't before.
        wiki.put("loops", &worker);
        std::fs::write(wiki.path("next.worker").join("state"), "running\n")?;
        std::fs::write(wiki.path("next.migrate").join("state"), "stopped\n")?;

        let deployed = wiki.ended(deployment.id).await?;

        let log = log(&deployed);
        assert_eq!(deployed.status, "succeeded", "{log}");
        assert_eq!(wiki.runs("worker"), Some(worker), "{log}");
        assert!(
            place(log, "▸ Watch worker for") < place(log, "▸ Stop the old web"),
            "{log}"
        );
        wiki.removed().await?;
    }

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_check_is_asked_again_at_the_very_end(app: Application) -> laravel::Result<()> {
    let api = format!("  api:\n    image: APP-api:1\n{CHECK}");
    let wiki = Wiki::new(&app).await?;
    wiki.image("api");
    wiki.save_compose("one", &format!("{DB}{api}{VOLUMES}")).await?;
    assert_eq!(wiki.deploy().await?.status, "succeeded");
    let old = Old::of(&wiki, &["api", "db"]);
    // The file has a new service, so both checks are left to the end.
    wiki.save_compose("two", &format!("{DB}{api}  zoo:\n    image: APP-zoo:1\n{VOLUMES}"))
        .await?;
    let (db, slow) = (wiki.image("db"), wiki.image("api"));
    wiki.put("slow", &slow);
    let deployment = deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub()).await?;
    wiki.until_said(deployment.id, "▸ api: waiting to be healthy").await?;
    let so_far = Deployment::find_or_fail(deployment.id).await?;
    assert!(log(&so_far).contains("db: healthy after"), "{}", log(&so_far));

    wiki.put("sick", &db);
    wiki.take("slow");
    let failed = wiki.ended(deployment.id).await?;

    assert_eq!(failed.status, "failed", "{}", log(&failed));
    assert!(
        log(&failed).contains("✗ db turned unhealthy. The version before it runs again."),
        "{}",
        log(&failed)
    );
    assert_eq!(Old::of(&wiki, &["api", "db"]), old);
    assert_eq!(wiki.containers(), ["api", "db"]);

    Ok(())
}

/// How often the stand-in started the old container of a service.
fn starts(wiki: &Wiki, service: &str) -> usize {
    wiki.about(service, "starts").map_or(0, |starts| starts.lines().count())
}

#[laravel::test(app = crate::hub)]
async fn a_job_that_finished_meanwhile_is_not_run_again(app: Application) -> laravel::Result<()> {
    let compose = format!("{DB}  import:\n    image: APP-import:1\n    restart: 'no'\n{VOLUMES}");
    let imports = async || -> laravel::Result<(Wiki, Deployment)> {
        let wiki = Wiki::new(&app).await?;
        wiki.image("import");
        wiki.save_compose("one", &compose).await?;
        assert_eq!(wiki.deploy().await?.status, "succeeded");
        assert_eq!((wiki.runs("import").is_some(), starts(&wiki, "import")), (true, 1));
        wiki.image("import");
        let slow = wiki.image("db");
        wiki.put("slow", &slow);
        let deployment = deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub()).await?;
        wiki.until_said(deployment.id, "▸ db: waiting to be healthy").await?;
        Ok((wiki, deployment))
    };
    let ends_well = |wiki: &Wiki| std::fs::write(wiki.path("import").join("state"), "stopped\n");

    let (wiki, mut deployment) = imports().await?;
    ends_well(&wiki)?;
    deploys::cancel(&mut deployment).await?;
    let cancelled = wiki.ended(deployment.id).await?;
    assert_eq!(cancelled.status, "cancelled", "{}", log(&cancelled));
    assert!(wiki.runs("db").is_some());
    assert_eq!(starts(&wiki, "import"), 1, "{}", log(&cancelled));
    assert_eq!(wiki.about("import", "restart").as_deref(), Some("no"));
    assert_eq!(wiki.service().await?.status, "running");

    // Its hub died in that wait, and the first way out didn't get through.
    let (wiki, deployment) = imports().await?;
    ends_well(&wiki)?;
    let is_of = |runner: Option<String>| async move {
        update!(Deployment::query().filter(Deployment::id.eq(deployment.id)) { runner: runner }).await
    };
    is_of(Some("web-of-before/1".into())).await?;
    let asked = || wiki.calls().iter().filter(|call| call.starts_with("inspect")).count();
    until(async || {
        let before = asked();
        laravel::task::sleep(Duration::from_millis(1500)).await;
        Ok(asked() == before)
    })
    .await?;
    is_of(None).await?;
    wiki.put("fail", "^rm .*next\n^stop next");
    let mut row = taken_over(deployment.id).await?;
    let so_far = log(&row).to_owned();
    assert_eq!(rollouts::undo(&wiki.hub(), &mut row, so_far).await?, Way::LetGo);
    wiki.take("fail");
    let mut row = taken_over(deployment.id).await?;
    let so_far = log(&row).to_owned();
    assert_eq!(rollouts::undo(&wiki.hub(), &mut row, so_far).await?, Way::Ended);
    assert_eq!(starts(&wiki, "import"), 1, "{}", log(&row));
    assert!(wiki.runs("db").is_some());

    // One that was stopped halfway has to do its work.
    let (wiki, deployment) = imports().await?;
    wiki.put("fail", "^start next.*-import");
    wiki.take("slow");
    let failed = wiki.ended(deployment.id).await?;
    assert_eq!(failed.status, "failed", "{}", log(&failed));
    assert_eq!(starts(&wiki, "import"), 2, "{}", log(&failed));
    assert!(wiki.runs("import").is_some());

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn never_stopped_is_said_of_what_runs(app: Application) -> laravel::Result<()> {
    let worker = "  worker:\n    image: APP-worker:1\n";
    let wiki = Wiki::new(&app).await?;
    wiki.image("worker");
    wiki.save_compose("one", &format!("{DB}{worker}{VOLUMES}")).await?;
    assert_eq!(wiki.deploy().await?.status, "succeeded");
    let broken = wiki.image("worker");
    wiki.put("crashes", &broken);
    wiki.put("hold", "^start next");
    let before = wiki.calls().len();
    let deployment = deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub()).await?;
    until(async || Ok(wiki.calls()[before..].iter().any(|call| call.starts_with("start next")))).await?;
    std::fs::write(wiki.path("worker").join("state"), "stopped\n")?;
    wiki.take("hold");

    let failed = wiki.ended(deployment.id).await?;

    assert_eq!(failed.status, "failed");
    assert!(
        log(&failed)
            .trim_end()
            .ends_with("The old worker doesn't run, and this deploy did not stop it."),
        "{}",
        log(&failed)
    );
    assert!(wiki.runs("db").is_some());
    let told = told().await?;
    assert!(!told.contains("still runs"), "{told}");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn what_a_check_printed_stays_in_the_log(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let sick = wiki.image("db");
    wiki.put("sick", &sick);
    wiki.put("prints", "no route for postgres://app:hunter2@db");

    let failed = wiki.deploy().await?;

    let log = log(&failed);
    assert!(
        log.contains("  The last check of db said (exit 1): no route for postgres://app:hunter2@db\n"),
        "{log}"
    );
    assert!(
        log.contains("✗ db turned unhealthy. The version before it runs again."),
        "{log}"
    );
    let told = told().await?;
    assert!(told.contains("turned unhealthy") && !told.contains("hunter2"), "{told}");

    Ok(())
}

fn change(image: &str) -> ImageChange {
    ImageChange {
        image: image.into(),
        from: Some("sha256:aa".into()),
        to: "sha256:bb".into(),
        version: None,
    }
}

#[laravel::test(app = crate::hub)]
async fn an_update_starts_from_what_runs_and_touches_nothing_else(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let old = Old::of(&wiki, &["db"]);
    // An edit that was never deployed, and newer images for both.
    wiki.save_compose("edited", &pair().replace("8080", "9090")).await?;
    let web = wiki.image("web");
    wiki.image("db");
    let before = wiki.calls().len();
    let service = wiki.service().await?;

    let images = BTreeMap::from([("web".to_owned(), change("web:latest"))]);
    let runs = rollbacks::current(&service).await?.unwrap().id;
    let update = deploys::claim_update(&service, runs, images)
        .await?
        .expect("nothing else is going on");
    assert_eq!(update.trigger.as_deref(), Some(Trigger::Update.name()));
    wiki.put("hold", "^stop");
    let running = laravel::task::spawn(deploys::running(update.id, Action::Deploy, wiki.hub()));
    until(async || Ok(wiki.calls()[before..].iter().any(|call| call.starts_with("stop")))).await?;
    assert_eq!(wiki.service().await?.status, "updating");
    wiki.take("hold");
    running.await??;

    let update = Deployment::find_or_fail(update.id).await?;
    assert_eq!(update.status, "succeeded", "{}", log(&update));
    assert_eq!(wiki.runs("web"), Some(web));
    assert_eq!(
        wiki.about("web", "ports").as_deref(),
        Some("8080:80"),
        "the edit is not live"
    );
    assert_eq!(Old::of(&wiki, &["db"]), old);
    let calls = wiki.calls().split_off(before);
    let service = wiki.service().await?;
    // The random end of the app name may begin with `db` too.
    let db = format!("{}-db", service.app_name);
    assert!(
        !calls.iter().any(|call| call.starts_with("pull") && call.contains(&db)),
        "{calls:#?}"
    );
    assert!(service.compose.starts_with("# edited"), "and still saved");
    assert_eq!(service.status, "running");
    assert!(
        update.compose.unwrap().starts_with("# one"),
        "the next update starts from here"
    );

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn an_update_needs_to_know_what_runs(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let web = wiki.runs("web");
    let refused = async |why: &str| -> laravel::Result<()> {
        let images = BTreeMap::from([("web".to_owned(), change("web:latest"))]);
        let service = wiki.service().await?;
        let runs = rollbacks::current(&service).await?.unwrap().id;
        let update = deploys::claim_update(&service, runs, images).await?.unwrap();
        deploys::running(update.id, Action::Deploy, wiki.hub()).await?;
        let update = Deployment::find_or_fail(update.id).await?;
        assert_eq!(update.status, "failed");
        assert!(log(&update).contains(why), "{}", log(&update));
        assert_eq!(wiki.runs("web"), web);
        Ok(())
    };

    wiki.image("web");
    std::fs::write(wiki.path("db").join("state"), "stopped\n")?;
    refused("db doesn't run, so nothing was updated.").await?;
    let mut deployment = rollbacks::current(&wiki.service().await?).await?.unwrap();
    update!(deployment {
        containers: None::<String>
    })
    .await?;
    refused("The hub doesn't know what runs. Deploy it once more, then the hub can update it.").await?;

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn what_a_deploy_can_cost_is_said_before_anything_stops(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let unnamed = pair().replace("['data:/d']", "['data:/d', '/scratch']");
    wiki.save_compose("two", &unnamed).await?;
    assert_eq!(wiki.deploy().await?.status, "succeeded");
    wiki.image("db");

    let deployed = wiki.deploy().await?;

    let log = log(&deployed);
    let said = "! db keeps data in an unnamed volume at /scratch. It is deleted with the old container: give it a name \
                under volumes.";
    assert!(place(log, said) < place(log, "Stop the old db"), "{log}");
    assert!(!log.contains("can't change how a container restarts"), "{log}");

    // So is what goes with a service that got another name, or that the file doesn't have any more.
    let cached = |name: &str| {
        let cache = format!("  {name}:\n    image: APP-cache:1\n    volumes: ['/scratch']\n{VOLUMES}");
        pair().replace(VOLUMES, &cache)
    };
    wiki.save_compose("three", &cached("cache")).await?;
    assert_eq!(wiki.deploy().await?.status, "succeeded");
    for (compose, dropped) in [(cached("store"), "cache"), (pair(), "store")] {
        wiki.save_compose("four", &compose).await?;
        let deployed = wiki.deploy().await?;
        let log = deployed.log.unwrap_or_default();
        let said = format!(
            "! {dropped} keeps data in an unnamed volume at /scratch. It is deleted with its container, which the \
             Compose file no longer lists."
        );
        let removed = format!("▸ Remove {}-{dropped}", wiki.service.app_name);
        assert!(place(&log, &said) < place(&log, &removed), "{log}");
    }

    Ok(())
}

fn on_an_old_podman() -> Application {
    app::testing::configure()
        .with_env("HUB_PODMAN", wiki::old_podman().to_string_lossy())
        .create()
}

#[laravel::test(app = crate::on_an_old_podman)]
async fn a_podman_that_cannot_change_policies_is_told_of(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::on(&app, &wiki::old_podman()).await?;
    wiki.save_compose("one", &pair()).await?;
    assert_eq!(wiki.deploy().await?.status, "succeeded");
    wiki.image("db");

    let deployed = wiki.deploy().await?;

    assert_eq!(deployed.status, "succeeded", "{}", log(&deployed));
    let log = log(&deployed);
    let said = "! Podman 4.9 can't change how a container restarts; 5.1 can. A reboot in the middle of a deploy can start \
                the old and the new container together.";
    assert!(place(log, said) < place(log, "Stop the old db"), "{log}");
    assert!(!wiki.calls().iter().any(|call| call.starts_with("update")));
    assert_eq!(wiki.about("db", "restart").as_deref(), Some("always"));

    Ok(())
}

/// Serves the page in /tmp/page, and stops when it is asked to.
const SERVE: &str = r#"cat > /tmp/answer <<'EOF'
#!/bin/sh
while read -r line && [ ${#line} -gt 1 ]; do :; done
printf 'HTTP/1.0 200 OK\r\n\r\n'
cat /tmp/page
EOF
chmod +x /tmp/answer
trap 'exit 0' TERM
nc -lk -p 80 -e /tmp/answer &
wait"#;

/// Asks a page ten times a second and keeps what it said.
struct Visitor {
    stop: Arc<AtomicBool>,
    asking: std::thread::JoinHandle<Vec<Option<String>>>,
}

impl Visitor {
    fn of(port: u16) -> Self {
        let ask = move || {
            let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).ok()?;
            stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
            stream.write_all(b"GET / HTTP/1.0\r\n\r\n").ok()?;
            let mut answer = String::new();
            stream.read_to_string(&mut answer).ok()?;
            Some(answer.split_once("\r\n\r\n")?.1.trim().to_owned())
        };
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let asking = std::thread::spawn(move || {
            let mut answers = Vec::new();
            while !stopped.load(Ordering::Relaxed) {
                answers.push(ask());
                std::thread::sleep(Duration::from_millis(100));
            }
            answers
        });

        Self { stop, asking }
    }

    /// How many questions there were, how many went without an answer, and the last answer.
    fn heard(self) -> (usize, usize, Option<String>) {
        self.stop.store(true, Ordering::Relaxed);
        let answers = self.asking.join().unwrap();
        let missed = answers.iter().filter(|answer| answer.is_none()).count();
        (answers.len(), missed, answers.into_iter().next_back().flatten())
    }
}

fn hasty_real_podman() -> Application {
    app::testing::configure()
        .with_env("HUB_PODMAN", "podman")
        .with_env("HUB_DEPLOY_WATCH_SECONDS", "2")
        .create()
}

/// The whole way on this machine's Podman, with somebody looking at the page all the while:
/// `cargo test --test rollouts -- --ignored --nocapture`.
#[laravel::test(app = crate::hasty_real_podman)]
#[ignore]
async fn a_real_page_outlives_a_broken_version(app: Application) -> laravel::Result<()> {
    const PORT: u16 = 28133;
    let hub = app.config().section::<Hub>().clone();
    let project = create!(Project { name: "Lab" }).await?;
    // The database counts its starts in its volume; the web server has only a port.
    let compose = |web: &str, db: &str| {
        let command = |script: &str| format!("[sh, -c, {:?}]", script.replace('$', "$$"));
        let (web, db) = (command(web), command(&format!("echo x >> /d/starts\n{db}")));
        format!(
            "services:\n  db:\n    image: mirror.gcr.io/library/alpine:3\n    command: {db}\n    volumes: ['data:/d']\n    healthcheck: {{test: 'test -f /d/starts', interval: 1s}}\n  web:\n    image: mirror.gcr.io/library/alpine:3\n    command: {web}\n    ports: ['127.0.0.1:{PORT}:80']\n    depends_on: {{db: {{condition: service_healthy}}}}\nvolumes: {{data: {{}}}}\n"
        )
    };
    let page = |version: &str| format!("echo {version} > /tmp/page\n{SERVE}");
    let sleep = "trap 'exit 0' TERM\nsleep 900 &\nwait";
    let app_name = format!("rizzy-probe-rollout-page-{}", hub_ops::hex(3));
    let service = create!(Service {
        project: &project,
        name: "Probe",
        compose: compose(&page("one"), sleep),
        app_name: &app_name,
    })
    .await?;
    let deploy = async |compose: String| -> laravel::Result<Deployment> {
        let mut service = Service::find_or_fail(service.id).await?;
        update!(service { compose }).await?;
        let deployment = deploys::start(&service, Action::Deploy, hub.clone()).await?;
        // Longer than `until`: these containers are real.
        for _ in 0..600 {
            if !Deployment::find_or_fail(deployment.id).await?.is_active() {
                break;
            }
            laravel::task::sleep(Duration::from_millis(200)).await;
        }
        let deployment = Deployment::find_or_fail(deployment.id).await?;
        println!("{}\n", log(&deployment));
        Ok(deployment)
    };
    let ids = async || -> laravel::Result<BTreeMap<String, String>> {
        let listed = hub.containers().stack_containers(&app_name).await?;
        Ok(listed
            .into_iter()
            .map(|container| (container.name.replace(&format!("{app_name}-"), ""), container.id))
            .collect())
    };

    let mut ended = vec![deploy(compose(&page("one"), sleep)).await?.status];
    let first = ids().await?;
    laravel::task::sleep(Duration::from_secs(1)).await;

    // Broken: its port is the old one's, which has to stop for it and comes back.
    let visitor = Visitor::of(PORT);
    ended.push(deploy(compose("echo no such flag; exit 2", sleep)).await?.status);
    laravel::task::sleep(Duration::from_secs(1)).await;
    let broken = visitor.heard();
    let after_broken = ids().await?;

    // A database whose check says no, with its volume.
    let unwell = compose(&page("one"), sleep).replace("test -f /d/starts", "echo not today; exit 1");
    let failed = deploy(unwell).await?;
    assert!(log(&failed).contains("The last check of db said (exit 1): not today"));
    assert!(log(&failed).contains("✗ db turned unhealthy. The version before it runs again."));
    ended.push(failed.status);
    let after_unwell = ids().await?;

    // A database that doesn't start: the old one has to stop for it and comes back.
    let visitor = Visitor::of(PORT);
    ended.push(deploy(compose(&page("one"), "exit 3")).await?.status);
    let no_database = visitor.heard();
    let after_database = ids().await?;

    // One that works.
    let visitor = Visitor::of(PORT);
    ended.push(deploy(compose(&page("two"), sleep)).await?.status);
    laravel::task::sleep(Duration::from_secs(1)).await;
    let works = visitor.heard();
    let after_good = ids().await?;
    let starts = hub
        .containers()
        .exec_in(&format!("{app_name}-db"), &["cat", "/d/starts"])
        .await?;

    let removal = deploys::start(&service, Action::Remove { volumes: true }, hub.clone()).await?;
    until(async || Ok(Deployment::find(removal.id).await?.is_none())).await?;

    println!("broken: {broken:?}\nno database: {no_database:?}\nworks: {works:?}");
    assert_eq!(ended, ["succeeded", "failed", "failed", "failed", "succeeded"]);
    // It is asked ten times a second.
    assert!(broken.1 < 300, "away for less than 30 s");
    assert_eq!(broken.2.as_deref(), Some("one"));
    assert_eq!(after_broken, first, "the same containers");
    assert_eq!(after_unwell, first);
    assert_eq!((no_database.1, no_database.2.as_deref()), (0, Some("one")));
    assert_eq!(after_database, first);
    assert_eq!(works.2.as_deref(), Some("two"));
    assert_eq!(
        after_good["db"], first["db"],
        "an unchanged database keeps its container"
    );
    assert_ne!(after_good["web"], first["web"]);
    assert!(
        starts.lines().count() >= 5,
        "its own, two broken ones' and its returns: {starts}"
    );

    Ok(())
}

/// What an earlier deploy left is known by its ID: whoever took the row over may have made others with the
/// same names.
#[laravel::test(app = crate::hub)]
async fn leftovers_are_cleared_by_their_owner_alone(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    for service in ["db", "web"] {
        let left = wiki.path(&format!("next.{service}"));
        std::fs::create_dir_all(&left)?;
        for file in std::fs::read_dir(wiki.path(service))? {
            let file = file?;
            std::fs::copy(file.path(), left.join(file.file_name()))?;
        }
        std::fs::write(left.join("id"), hub_ops::hex(32))?;
    }
    let ids = ["next.db", "next.web"].map(|name| wiki.about(name, "id").unwrap());
    let before = wiki.calls().len();
    wiki.put("hold", "^rm ");
    let deployment = deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub()).await?;
    let removals = || -> Vec<String> {
        let calls = wiki.calls().split_off(before);
        calls.into_iter().filter(|call| call.starts_with("rm ")).collect()
    };
    until(async || Ok(!removals().is_empty())).await?;
    let row = Deployment::query().filter(Deployment::id.eq(deployment.id));
    update!(row {
        runner: Some("somebody/else".to_owned())
    })
    .await?;
    wiki.take("hold");
    laravel::task::sleep(Duration::from_secs(2)).await;

    assert_eq!(removals(), [format!("rm --force --volumes {}", ids[0])]);
    assert_eq!(wiki.containers(), ["db", "next.web", "web"]);

    Ok(())
}

/// A pull or a build can take an hour.
#[laravel::test(app = crate::hub)]
async fn what_goes_down_during_a_pull_is_not_unchanged(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let deploy = async |update: Option<&str>| -> laravel::Result<Deployment> {
        let before = wiki.calls().len();
        wiki.put("hold", "^pull");
        let service = wiki.service().await?;
        let id = match update {
            None => deploys::start(&service, Action::Deploy, wiki.hub()).await?.id,
            Some(part) => {
                let images = BTreeMap::from([(part.to_owned(), change("x:latest"))]);
                let runs = rollbacks::current(&service).await?.unwrap().id;
                let update = deploys::claim_update(&service, runs, images).await?.unwrap().id;
                laravel::task::spawn(deploys::running(update, Action::Deploy, wiki.hub()));
                update
            }
        };
        until(async || Ok(wiki.calls()[before..].iter().any(|call| call.starts_with("pull")))).await?;
        std::fs::write(wiki.path("web").join("state"), "exited\n")?;
        wiki.take("hold");
        wiki.ended(id).await
    };
    let web = wiki.about("web", "id");

    let deployed = deploy(None).await?;

    assert_eq!(deployed.status, "succeeded", "{}", log(&deployed));
    assert!(
        !log(&deployed).contains("web is unchanged and keeps running"),
        "{}",
        log(&deployed)
    );
    assert!(wiki.runs("web").is_some(), "{}", log(&deployed));
    assert_ne!(wiki.about("web", "id"), web);

    let db = wiki.about("db", "id");
    wiki.image("db");
    let update = deploy(Some("db")).await?;
    assert_eq!(update.status, "failed", "{}", log(&update));
    assert!(
        log(&update).contains("web doesn't run, so nothing was updated."),
        "{}",
        log(&update)
    );
    assert_eq!(wiki.about("db", "id"), db);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn one_old_container_that_is_back_says_nothing_of_another(app: Application) -> laravel::Result<()> {
    for is_gone in [false, true] {
        let wiki = deployed(&app, &format!("{DB}{ALONE}{VOLUMES}")).await?;
        let sick = wiki.image("db");
        wiki.put("sick", &sick);
        wiki.image("web");
        wiki.put("hold", "^start next.*-db");
        let before = wiki.calls().len();
        let deployment = deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub()).await?;
        until(async || Ok(wiki.calls()[before..].iter().any(|call| call.starts_with("start next")))).await?;
        if is_gone {
            wiki.forget("web");
        } else {
            std::fs::write(wiki.path("web").join("state"), "exited\n")?;
        }
        wiki.take("hold");

        let failed = wiki.ended(deployment.id).await?;

        assert_eq!(failed.status, "failed");
        assert!(
            log(&failed).trim_end().ends_with(
                "✗ db turned unhealthy. The old db runs again. The old web doesn't run, and this deploy did not stop it."
            ),
            "{}",
            log(&failed)
        );
        assert!(wiki.runs("db").is_some());
        let told = told().await?;
        assert!(!told.contains("still runs"), "{told}");
        Notification::query().delete().await?;
        wiki.removed().await?;
    }

    Ok(())
}

/// One that holds a port has to stop for its new one, and this one had nothing to stop.
#[laravel::test(app = crate::hub)]
async fn one_that_was_down_before_its_turn_is_not_said_to_run(app: Application) -> laravel::Result<()> {
    let wiki = deployed(&app, &format!("{DB}{ALONE}    ports: ['8080:80']\n{VOLUMES}")).await?;
    std::fs::write(wiki.path("web").join("state"), "stopped\n")?;
    let sick = wiki.image("db");
    wiki.put("sick", &sick);
    wiki.image("web");

    let failed = wiki.deploy().await?;

    assert_eq!(failed.status, "failed");
    assert!(
        log(&failed).trim_end().ends_with(
            "✗ db turned unhealthy. The old db runs again. The old web doesn't run, and this deploy did not stop it."
        ),
        "{}",
        log(&failed)
    );
    assert_eq!((wiki.runs("db").is_some(), wiki.runs("web")), (true, None));
    let told = told().await?;
    assert!(!told.contains("still runs"), "{told}");

    Ok(())
}

/// Its engine starts it over and over, so it has to stop for the new one like any other.
#[laravel::test(app = crate::hub)]
async fn one_that_crashed_before_its_turn_is_not_said_to_run(app: Application) -> laravel::Result<()> {
    const CRASHES: &str = "The old web doesn't stay up, and didn't before this deploy.";
    let web = format!("{ALONE}    ports: ['8080:80']\n");
    for (compose, still_crashes, end) in [
        (
            format!("{DB}{web}{VOLUMES}"),
            true,
            format!("✗ db turned unhealthy. The old db runs again. {CRASHES}"),
        ),
        (
            format!("{DB}{web}{VOLUMES}"),
            false,
            "✗ db turned unhealthy. The version before it runs again.".to_owned(),
        ),
        (
            web,
            true,
            format!("✗ web doesn't stay up: it exited with code 2 and was started again 8 times. {CRASHES}"),
        ),
    ] {
        let wiki = deployed(&app, &compose).await?;
        std::fs::write(wiki.path("web").join("state"), "exited\n")?;
        let (old, sick, new) = (wiki.about("web", "image").unwrap(), wiki.image("db"), wiki.image("web"));
        wiki.put("sick", &sick);
        if still_crashes {
            wiki.put("crashes", &old);
        }
        if !compose.contains("db:") {
            wiki.put("crashes", &format!("{old}\n{new}"));
        }

        let failed = wiki.deploy().await?;

        assert_eq!(failed.status, "failed");
        assert!(log(&failed).trim_end().ends_with(&end), "{}", log(&failed));
        assert_eq!(wiki.about("web", "image"), Some(old));
        assert_eq!(wiki.runs("web").is_none(), still_crashes);
        assert_eq!(wiki.service().await?.status, "running", "it is no worse than before");
        let told = told().await?;
        assert_eq!(told.contains("still runs"), !still_crashes, "{told}");
        Notification::query().delete().await?;
        wiki.removed().await?;
    }

    Ok(())
}

/// The seconds in "db was down for 3 s at most", and whether they are a limit.
fn down_time(log: &str, service: &str) -> (u64, bool) {
    let said = format!("  {service} was down for ");
    let line = log[place(log, &said)..].lines().next().unwrap_or_default();
    let seconds = line[said.len()..].split(' ').next().and_then(|n| n.parse().ok());

    (
        seconds.unwrap_or_else(|| panic!("{line}")),
        line.ends_with(" s at most"),
    )
}

/// Another one can hold up the deploy for minutes, and then all of them go back.
#[laravel::test(app = crate::hub)]
async fn a_new_container_that_served_until_the_undo_is_no_down_time(app: Application) -> laravel::Result<()> {
    let web = format!("{ALONE}    ports: ['8080:80']\n");
    let both_checked = format!("{DB}{web}{CHECK}{VOLUMES}");
    let web_first = format!("{web}{DB}{VOLUMES}");
    // Whether each was away for all of the two hours, and whether that is the most it can have been.
    for (compose, slow, sick, db, web) in [
        // The new db is healthy at once, and web never.
        (&both_checked, "web", "web", (false, true), (true, false)),
        // The new db turns unhealthy meanwhile, nobody knows when, and web is healthy only at the end.
        (&both_checked, "web", "db", (true, true), (true, true)),
        // The new web has no check, and was watched before db had to stop.
        (&web_first, "db", "db", (true, false), (false, true)),
    ] {
        let wiki = deployed(&app, compose).await?;
        let images = BTreeMap::from(["db", "web"].map(|service| (service, wiki.image(service))));
        wiki.put("slow", &images[slow]);
        let deployment = deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub()).await?;
        wiki.until_said(deployment.id, &format!("▸ {slow}: waiting to be healthy"))
            .await?;
        app.travel(2.hours());
        wiki.put("sick", &images[sick]);
        wiki.take("slow");

        let failed = wiki.ended(deployment.id).await?;

        let log = log(&failed);
        assert!(log.contains(&format!("✗ {sick} turned unhealthy.")), "{log}");
        for (service, expected) in [("db", db), ("web", web)] {
            let (seconds, is_limit) = down_time(log, service);
            assert_eq!((seconds >= 7200, is_limit), expected, "{service}: {log}");
            assert!(!(600..7200).contains(&seconds), "{service}: {log}");
        }
        wiki.removed().await?;
    }

    Ok(())
}

fn watchful() -> Application {
    wiki::configured().with_env("HUB_DEPLOY_WATCH_SECONDS", "1").create()
}

/// A crash after its own proof, while a neighbour is still watched, is no part of what was proven.
#[laravel::test(app = crate::watchful)]
async fn one_that_falls_while_another_is_watched_replaces_nothing(app: Application) -> laravel::Result<()> {
    let wiki = deployed(&app, &format!("{ALONE}  worker:\n    image: APP-worker:1\n")).await?;
    let old = wiki.about("web", "id");
    let (web, worker) = (wiki.image("web"), wiki.image("worker"));
    wiki.put("crashes", &worker);
    let deployment = deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub()).await?;
    wiki.until_said(deployment.id, "▸ Watch web and worker").await?;
    let looks = || wiki.calls().iter().filter(|call| call.starts_with("ps ")).count();
    let before = looks();
    // By then web has run for its second.
    until(async || Ok(looks() >= before + 4)).await?;
    wiki.put("loops", &web);
    std::fs::write(wiki.path("next.worker").join("state"), "running\n")?;

    let mut proven = None;
    until(async || {
        let row = Deployment::find_or_fail(deployment.id).await?;
        proven = rollouts::held(&row).filter(|held| held.phase == Phase::Commit);
        Ok(proven.is_some())
    })
    .await?;
    let count = proven.and_then(|held| held.new.into_iter().find(|new| new.service == "web"));
    assert_eq!(
        count.map(|web| web.restarts),
        Some(0),
        "it had never been started again"
    );

    let failed = wiki.ended(deployment.id).await?;
    assert_eq!(failed.status, "failed", "{}", log(&failed));
    assert!(
        log(&failed).contains("✗ web went down after it was proven"),
        "{}",
        log(&failed)
    );
    assert_eq!(wiki.about("web", "id"), old);

    Ok(())
}

/// A neighbour that never came up may be why one that asks for it crashes.
#[laravel::test(app = crate::hub)]
async fn a_broken_neighbour_is_replaced_before_anybody_is_judged(app: Application) -> laravel::Result<()> {
    for state in ["exited", "paused", "running"] {
        let wiki = deployed(
            &app,
            &format!("{ALONE}  zdb:\n    image: APP-zdb:1\n    volumes: ['data:/d']\n{VOLUMES}"),
        )
        .await?;
        for service in ["web", "zdb"] {
            std::fs::write(wiki.path(service).join("state"), format!("{state}\n"))?;
        }
        if state == "running" {
            // Between two crashes, as Podman shows a crash loop at nearly every look.
            wiki.put("loops", &wiki.about("zdb", "image").unwrap());
        }
        wiki.image("web");
        let broken = wiki.image("web");
        wiki.put("crashes", &broken);

        let failed = wiki.deploy().await?;

        let log = log(&failed);
        assert!(
            place(log, "▸ Start zdb") < place(log, "▸ Watch web and zdb"),
            "{state}: {log}"
        );
        wiki.removed().await?;
    }

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn one_that_ends_at_once_is_found_before_a_wait_for_another(app: Application) -> laravel::Result<()> {
    let worker = "  worker:\n    image: APP-worker:1\n    depends_on: {db: {condition: service_healthy}}\n";
    let compose = format!("{ALONE}    ports: ['8080:80']\n{DB}{worker}{VOLUMES}");
    let wiki = deployed(&app, &compose).await?;
    let old = Old::of(&wiki, &["db", "web", "worker"]);
    // The database that stays was started again a moment ago.
    wiki.put("slow", &wiki.runs("db").unwrap());
    wiki.image("worker");
    let broken = wiki.image("web");
    wiki.put("crashes", &broken);

    let failed = wiki.deploy().await?;

    assert_eq!(failed.status, "failed");
    assert!(log(&failed).contains("✗ web doesn't stay up"), "{}", log(&failed));
    assert!(!log(&failed).contains("db: waiting"), "{}", log(&failed));
    assert_eq!(Old::of(&wiki, &["db", "web", "worker"]), old);

    Ok(())
}

/// Each look of the last round is quick enough by itself.
#[laravel::test(app = crate::hub)]
async fn a_cancel_ends_the_last_round_of_checks(app: Application) -> laravel::Result<()> {
    let services = ["a", "b", "c"];
    let compose: String = services
        .iter()
        .map(|name| format!("  {name}:\n    image: APP-{name}:1\n{CHECK}"))
        .collect();
    let wiki = deployed(&app, &compose).await?;
    for service in services {
        wiki.image(service);
    }
    let app_name = wiki.service.app_name.clone();
    wiki.put("lag", &format!("^inspect --type container next.{app_name}-.$"));
    let before = wiki.calls().len();
    let asked = |service: &str| {
        let question = format!("inspect --type container next.{app_name}-{service}");
        wiki.calls()[before..].iter().filter(|call| **call == question).count()
    };
    let mut deployment = deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub()).await?;
    // At its turn, and with those that are asked aloud at the end.
    until(async || Ok(asked("a") == 3)).await?;
    deploys::cancel(&mut deployment).await?;

    let ended = wiki.ended(deployment.id).await?;

    assert_eq!(ended.status, "cancelled", "{}", log(&ended));
    assert_eq!(asked("c"), 2, "{}", log(&ended));
    assert_eq!(wiki.containers(), services);

    Ok(())
}

#[laravel::test(app = crate::on_an_old_podman)]
async fn a_new_reader_beside_an_old_writer_keeps_the_row(app: Application) -> laravel::Result<()> {
    let with = |options: &str| format!("{ALONE}    volumes: ['data:/d{options}']\n{VOLUMES}");
    let wiki = Wiki::on(&app, &wiki::old_podman()).await?;
    wiki.image("web");
    wiki.save_compose("one", &with("")).await?;
    assert_eq!(wiki.deploy().await?.status, "succeeded");
    let old = Old::of(&wiki, &["web"]);
    wiki.save_compose("two", &with(":ro")).await?;
    wiki.put("hold", "^create");
    let before = wiki.calls().len();
    let deployment = deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub()).await?;
    until(async || Ok(wiki.calls()[before..].iter().any(|call| call.starts_with("create")))).await?;
    wiki.put("fail", "^inspect\n^rm ");
    wiki.take("hold");

    until(async || Ok(Deployment::find_or_fail(deployment.id).await?.runner.is_none())).await?;
    let mut row = taken_over(deployment.id).await?;
    assert_eq!(rollouts::held(&row).map(|held| held.phase), Some(Phase::Prepare));
    assert!(
        log(&row).contains("! Podman 4.9 can't change how a container restarts"),
        "{}",
        log(&row)
    );
    wiki.take("fail");
    let so_far = log(&row).to_owned();
    assert_eq!(rollouts::undo(&wiki.hub(), &mut row, so_far).await?, Way::Ended);
    assert_eq!(wiki.containers(), ["web"]);
    assert_eq!(Old::of(&wiki, &["web"]), old);

    Ok(())
}

/// Its engine brings back what it was told to stop, between two commands of the undo.
#[laravel::test(app = crate::hub)]
async fn a_new_container_that_comes_back_is_stopped_before_the_old_one_starts(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let old = Old::of(&wiki, &["db", "web"]);
    let sick = wiki.image("db");
    wiki.put("sick", &sick);
    wiki.put("fail", "^rm .*next\n^update --restart no next");
    let looks_at_the_old_one = format!("^inspect .*{}$", wiki.about("db", "id").unwrap());
    wiki.put("hold", &looks_at_the_old_one);
    let deployment = deploys::start(&wiki.service().await?, Action::Deploy, wiki.hub()).await?;
    let is_undone = |call: &String| call.starts_with("inspect") && call.ends_with(&looks_at_the_old_one[11..75]);
    until(async || Ok(wiki.calls().iter().any(is_undone))).await?;
    let before = wiki.calls().len();
    std::fs::write(wiki.path("next.db").join("state"), "running\n")?;
    wiki.take("hold");

    until(async || Ok(Deployment::find_or_fail(deployment.id).await?.runner.is_none())).await?;

    let calls = wiki.calls().split_off(before);
    let at = |call: String| calls.iter().position(|made| *made == call);
    let stop = at(format!("stop next.{}-db", wiki.service.app_name));
    let start = at(format!("start {}-db", wiki.service.app_name));
    assert!(stop.is_some() && stop < start, "{calls:#?}");
    assert_eq!(wiki.about("next.db", "state").as_deref(), Some("stopped"));
    wiki.take("fail");
    let mut row = taken_over(deployment.id).await?;
    let so_far = log(&row).to_owned();
    assert_eq!(rollouts::undo(&wiki.hub(), &mut row, so_far).await?, Way::Ended);
    assert_eq!(Old::of(&wiki, &["db", "web"]), old);

    Ok(())
}

/// The old one starts with nothing, so after a reboot the rejected version alone would write.
#[laravel::test(app = crate::hub)]
async fn a_rejected_container_that_starts_with_the_machine_keeps_the_row_beside_a_job(
    app: Application,
) -> laravel::Result<()> {
    let once = pair().replace("    volumes:", "    restart: 'no'\n    volumes:");
    let wiki = deployed(&app, &once).await?;
    wiki.save_compose("two", &pair()).await?;
    let old = Old::of(&wiki, &["db"]);
    let sick = wiki.image("db");
    wiki.put("sick", &sick);
    wiki.put("fail", "^rm .*next\n^update --restart no next");

    let mut row = let_go(&wiki).await?;

    assert_eq!(Old::of(&wiki, &["db"]), old);
    assert!(
        log(&row).contains("is stopped but can't be removed. It would start when the machine restarts, and "),
        "{}",
        log(&row)
    );
    wiki.take("fail");
    let so_far = log(&row).to_owned();
    assert_eq!(rollouts::undo(&wiki.hub(), &mut row, so_far).await?, Way::Ended);
    assert_eq!(wiki.containers(), ["db", "web"]);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_job_that_an_undo_ran_again_is_not_run_a_third_time(app: Application) -> laravel::Result<()> {
    let compose = format!("{DB}  import:\n    image: APP-import:1\n    restart: 'no'\n{VOLUMES}");
    for (state, status) in [("stopped", "running"), ("exited", "failed")] {
        let wiki = deployed(&app, &compose).await?;
        wiki.image("db");
        wiki.image("import");
        wiki.put("fail", "^start next.*-import\n^rm .*next.*-db\n^stop next.*-db");
        let mut row = let_go(&wiki).await?;
        assert_eq!(starts(&wiki, "import"), 2, "it was stopped halfway: {}", log(&row));
        std::fs::write(wiki.path("import").join("state"), format!("{state}\n"))?;

        let so_far = log(&row).to_owned();
        assert_eq!(rollouts::undo(&wiki.hub(), &mut row, so_far).await?, Way::LetGo);
        wiki.take("fail");
        let mut row = taken_over(row.id).await?;
        let so_far = log(&row).to_owned();
        assert_eq!(rollouts::undo(&wiki.hub(), &mut row, so_far).await?, Way::Ended);

        assert_eq!(starts(&wiki, "import"), 2, "{state}: {}", log(&row));
        assert!(wiki.runs("db").is_some());
        assert_eq!(wiki.containers(), ["db", "import"]);
        let failed = log(&row).contains("import was started again and doesn't stay up: it exited with code 2");
        assert_eq!(failed, state == "exited", "{}", log(&row));
        assert_eq!(wiki.service().await?.status, status);
        wiki.removed().await?;
    }

    Ok(())
}

/// The deploy that follows a restore is recorded after a push that waited for the restore, and runs before it.
#[laravel::test(app = crate::hub)]
async fn a_push_that_waited_is_what_runs_in_the_end(app: Application) -> laravel::Result<()> {
    let wiki = installed(&app).await?;
    let restore = create!(Deployment {
        service: &wiki.service,
        action: "restore",
        trigger: "manual",
        status: "running",
        runner: operations::runner(),
        heartbeat_at: laravel::now(),
        changed: Some(true),
    })
    .await?;
    let pushed = deploys::start_or_wait(&wiki.service().await?, wiki.hub()).await?;
    assert_eq!(pushed.status, "waiting");
    create!(Deployment {
        service: &wiki.service,
        action: "deploy",
        trigger: "restore",
        status: "succeeded",
        changed: Some(true),
        finished_at: laravel::now(),
    })
    .await?;
    restore.delete().await?;
    app.travel(5.seconds());

    app.tick("waiting-deploys").await?;
    let of = || Deployment::query().filter(Deployment::uuid.eq(pushed.uuid));
    until(async || Ok(of().first_or_fail().await?.finished_at.is_some())).await?;

    let ran = of().first_or_fail().await?;
    assert_eq!(ran.status, "succeeded", "{}", log(&ran));
    assert_eq!((ran.trigger, ran.created_at), (pushed.trigger, pushed.created_at));
    let current = rollbacks::current(&wiki.service().await?).await?;
    assert_eq!(current.map(|current| current.uuid), Some(pushed.uuid));

    Ok(())
}
