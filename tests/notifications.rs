//! What the hub notices, whom it tells, and how: the health watch with made-up samples, and
//! each kind of channel against a receiver faked in-process.

use app::config::hub::Hub;
use app::events::{OperationFinished, OperationKind, Outcome};
use app::listeners::notify_about_operation;
use app::models::{
    Certificate, Database, HealthProblem, Notification, NotificationChannel, NotificationDelivery, Project, Server,
    ServerSample, Service, User,
};
use app::support::live_status::LiveStatuses;
use app::support::notifications::{self, Kind, Message};
use app::support::{deploys, health_watch, lists};
use hub_ops::host::{ContainerSample, Sample, Usage};
use laravel::http::client::{self, HttpFake};
use laravel::model::{create, update};
use laravel::str::Uuid;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::tz::TimeZone;
use laravel::time::{Timestamp, ToSpan};
use serde_json::{Value, json};

const BOT: &str = "123456:ABC-DEF_1234";
const DISCORD: &str = "https://discord.com/api/webhooks/42/s3cret-part";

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

async fn server(name: &str) -> laravel::Result<Server> {
    create!(Server {
        name,
        host: "192.168.0.114",
        username: "rizzy",
        public_key: "ssh-ed25519 AAAA",
        status: "ready",
    })
    .await
}

async fn service(server: &Server, name: &str) -> laravel::Result<Service> {
    let project = create!(Project { name: "Lab" }).await?;

    create!(Service {
        project: &project,
        server_id: Some(server.id),
        name,
        app_name: "wiki-ab12cd",
        compose: "services: {web: {image: nginx}}",
        status: "running",
    })
    .await
}

fn container(name: &str, state: &str) -> ContainerSample {
    ContainerSample {
        name: name.into(),
        state: state.into(),
        exit_code: if state == "running" { 0 } else { 1 },
        restart_policy: "always".into(),
        ..ContainerSample::default()
    }
}

fn of_wiki(state: &str) -> ContainerSample {
    ContainerSample {
        stack: Some("wiki-ab12cd".into()),
        ..container("wiki-ab12cd-web", state)
    }
}

fn sample(disk_percent: i64, containers: &[ContainerSample]) -> Result<Sample, String> {
    let usage = |percent| Usage {
        used_bytes: percent * 1_000_000_000,
        total_bytes: 100_000_000_000,
    };

    Ok(Sample {
        cpu_percent: Some(12),
        memory: Some(usage(40)),
        disk: Some(usage(disk_percent)),
        containers: Ok(containers.to_vec()),
    })
}

/// The stand-in for the hub's own Podman. No test has a machine of its own behind `nas`.
fn engine() -> hub_ops::Containers {
    laravel::config().section::<Hub>().containers()
}

async fn look(server: &Server, sample: Result<Sample, String>) -> laravel::Result<()> {
    health_watch::record(
        Some(Server::find_or_fail(server.id).await?),
        &engine(),
        sample,
        laravel::now().timestamp(),
    )
    .await
}

fn silence() -> Result<Sample, String> {
    Err("ssh failed: connection timed out".into())
}

async fn told() -> laravel::Result<Vec<(String, String)>> {
    Ok(Notification::query()
        .order_by(Notification::id.asc())
        .get()
        .await?
        .into_iter()
        .map(|n| (n.status, n.title))
        .collect())
}

fn one(status: &str, title: &str) -> (String, String) {
    (status.into(), title.into())
}

#[laravel::test]
async fn an_unreachable_server_is_told_once_and_once_when_it_is_back(_app: Application) -> laravel::Result<()> {
    let nas = server("nas").await?;
    look(&nas, sample(40, &[])).await?;

    look(&nas, silence()).await?;
    assert_eq!(told().await?, []);
    look(&nas, silence()).await?;
    look(&nas, silence()).await?;
    assert_eq!(told().await?, [one("unreachable", "nas is unreachable")]);

    let down = Server::find_or_fail(nas.id).await?;
    assert_eq!(down.status, "unreachable");
    assert_eq!(down.sample_error.as_deref(), Some("ssh failed: connection timed out"));
    // The last known figures stay.
    assert_eq!(down.disk_used_bytes, Some(40_000_000_000));

    look(&nas, sample(41, &[])).await?;
    look(&nas, sample(41, &[])).await?;
    assert_eq!(
        told().await?,
        [
            one("unreachable", "nas is unreachable"),
            one("connected", "nas answers again")
        ]
    );
    let back = Server::find_or_fail(nas.id).await?;
    assert_eq!((back.sample_error, back.cpu_percent), (None, Some(12)));
    assert_ne!(back.status, "unreachable");

    for _ in 0..12 {
        look(&nas, sample(41, &[])).await?;
    }
    assert_eq!(HealthProblem::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn one_missed_look_is_no_news(_app: Application) -> laravel::Result<()> {
    let nas = server("nas").await?;
    for _ in 0..3 {
        look(&nas, silence()).await?;
        look(&nas, sample(40, &[])).await?;
    }

    assert_eq!(told().await?, []);

    Ok(())
}

#[laravel::test]
async fn a_disk_around_the_limit_is_told_once(_app: Application) -> laravel::Result<()> {
    let nas = server("nas").await?;
    for percent in [91, 92, 89, 90, 88, 91] {
        look(&nas, sample(percent, &[])).await?;
    }
    assert_eq!(told().await?, [one("warn", "Disk 92% full on nas")]);

    look(&nas, sample(70, &[])).await?;
    look(&nas, sample(70, &[])).await?;
    assert_eq!(told().await?.last(), Some(&one("ok", "Disk has room again on nas")));

    Ok(())
}

#[laravel::test]
async fn a_dead_container_of_a_running_service_is_told_and_links_to_it(_app: Application) -> laravel::Result<()> {
    let nas = server("nas").await?;
    let wiki = service(&nas, "Wiki").await?;

    // Dead since before the hub looked for the first time.
    look(&nas, sample(40, &[of_wiki("exited")])).await?;
    look(&nas, sample(40, &[of_wiki("exited")])).await?;
    look(&nas, sample(40, &[of_wiki("exited")])).await?;
    assert_eq!(told().await?, [one("failed", "wiki-ab12cd-web is down on nas")]);
    let alert = Notification::query().first().await?.unwrap();
    assert_eq!(alert.kind, Kind::Containers);
    assert_eq!(alert.path, Some(format!("/services/{}", wiki.uuid)));

    // While the machine is silent nobody knows, so nothing is claimed.
    look(&nas, silence()).await?;
    look(&nas, sample(40, &[of_wiki("running")])).await?;
    look(&nas, sample(40, &[of_wiki("running")])).await?;
    assert_eq!(
        told().await?.last(),
        Some(&one("running", "wiki-ab12cd-web runs again on nas"))
    );

    Ok(())
}

#[laravel::test]
async fn a_container_with_a_name_of_its_own_is_told_by_it(_app: Application) -> laravel::Result<()> {
    let nas = server("nas").await?;
    let mut wiki = service(&nas, "Wiki").await?;
    update!(wiki {
        compose: "services: {web: {image: nginx, labels: {rizzy.name: Front page}}}"
    })
    .await?;

    let worker = |state| ContainerSample {
        name: "wiki-ab12cd-worker".into(),
        ..of_wiki(state)
    };
    look(&nas, sample(40, &[of_wiki("running"), worker("running")])).await?;
    for _ in 0..2 {
        look(&nas, sample(40, &[of_wiki("exited"), worker("running")])).await?;
    }
    let seen = LiveStatuses::load().await?.of(&wiki).seen.unwrap();
    assert_eq!(
        seen.detail.as_deref(),
        Some("1 of 2 containers in trouble (Front page)")
    );
    for _ in 0..2 {
        look(&nas, sample(40, &[of_wiki("running"), worker("running")])).await?;
    }
    assert_eq!(
        told().await?,
        [
            one("failed", "Front page is down on nas"),
            one("running", "Front page runs again on nas"),
        ]
    );
    for alert in Notification::query().get().await? {
        assert!(alert.body.unwrap().ends_with(" The container is wiki-ab12cd-web."));
    }

    Ok(())
}

#[laravel::test]
async fn containers_that_are_down_on_purpose_are_left_alone(_app: Application) -> laravel::Result<()> {
    let nas = server("nas").await?;
    let mut wiki = service(&nas, "Wiki").await?;
    let job = ContainerSample {
        restart_policy: "no".into(),
        ..container("backup-job", "exited")
    };
    let long_dead = container("old-experiment", "exited");

    deploys_row(&wiki, "running").await?;
    for _ in 0..3 {
        look(&nas, sample(40, &[of_wiki("exited"), job.clone(), long_dead.clone()])).await?;
    }
    assert_eq!(told().await?, []);

    app::models::Deployment::query().delete().await?;
    update!(wiki { status: "stopped" }).await?;
    for _ in 0..3 {
        look(&nas, sample(40, &[of_wiki("exited"), job.clone(), long_dead.clone()])).await?;
    }
    assert_eq!(told().await?, []);

    Ok(())
}

async fn deploys_row(service: &Service, status: &str) -> laravel::Result<app::models::Deployment> {
    create!(app::models::Deployment {
        service: service,
        action: "deploy",
        status,
        runner: Some("cli-elsewhere/1".to_owned()),
        heartbeat_at: laravel::now(),
    })
    .await
}

#[laravel::test]
async fn a_container_nobody_deployed_is_told_when_it_stops_but_not_when_it_is_removed(
    _app: Application,
) -> laravel::Result<()> {
    let nas = server("nas").await?;
    let (up, down) = (container("plex", "running"), container("plex", "exited"));

    look(&nas, sample(40, std::slice::from_ref(&up))).await?;
    look(&nas, sample(40, std::slice::from_ref(&down))).await?;
    look(&nas, sample(40, &[down])).await?;
    assert_eq!(told().await?, [one("failed", "plex is down on nas")]);

    look(&nas, sample(40, &[])).await?;
    assert_eq!(told().await?.len(), 1);
    assert_eq!(HealthProblem::query().count().await?, 0);

    Ok(())
}

/// Knows one container, whose labels name it.
fn app_with_plex() -> Application {
    use std::os::unix::fs::PermissionsExt;

    let podman = std::env::temp_dir().join(format!("rizzy-plex-podman-{}", std::process::id()));
    std::fs::write(
        &podman,
        r#"#!/bin/sh
[ "$*" = "inspect --type container plex" ] || exit 125
echo '[{"Id":"1","Name":"plex","State":{"Status":"exited"},"Config":{"Labels":{"rizzy.name":"Plex at home"}}}]'
"#,
    )
    .unwrap();
    std::fs::set_permissions(&podman, std::fs::Permissions::from_mode(0o755)).unwrap();

    app::testing::configure()
        .with_env("HUB_PODMAN", podman.to_string_lossy())
        .create()
}

#[laravel::test(app = app_with_plex)]
async fn a_container_nobody_deployed_is_told_by_the_name_in_its_labels(_app: Application) -> laravel::Result<()> {
    let nas = server("nas").await?;
    let both = |state| sample(40, &[container("plex", state), container("sonarr", state)]);

    look(&nas, both("running")).await?;
    look(&nas, both("exited")).await?;
    look(&nas, both("exited")).await?;

    assert_eq!(
        told().await?,
        [
            one("failed", "Plex at home is down on nas"),
            // Its machine has no answer about this one.
            one("failed", "sonarr is down on nas"),
        ]
    );
    let first = Notification::query().order_by(Notification::id.asc()).first().await?;
    assert!(first.unwrap().body.unwrap().ends_with(" The container is plex."));

    Ok(())
}

#[laravel::test]
async fn a_service_without_any_container_is_told(_app: Application) -> laravel::Result<()> {
    let nas = server("nas").await?;
    service(&nas, "Wiki").await?;

    look(&nas, sample(40, &[])).await?;
    look(&nas, sample(40, &[])).await?;
    look(&nas, sample(40, &[of_wiki("running")])).await?;
    look(&nas, sample(40, &[of_wiki("running")])).await?;

    assert_eq!(
        told().await?,
        [
            one("failed", "Wiki has no containers on nas"),
            one("running", "Wiki has its containers back on nas"),
        ]
    );

    Ok(())
}

#[laravel::test]
async fn containers_the_engine_told_nothing_about_are_not_missing(_app: Application) -> laravel::Result<()> {
    let nas = server("nas").await?;
    let wiki = service(&nas, "Wiki").await?;
    let untold = |state| ContainerSample {
        uninspected: true,
        ..ContainerSample {
            name: "wiki-ab12cd-web".into(),
            state: String::from(state),
            ..ContainerSample::default()
        }
    };

    for _ in 0..3 {
        look(&nas, sample(40, &[untold("running"), container("plex", "running")])).await?;
    }
    assert_eq!(told().await?, []);
    assert_eq!(LiveStatuses::load().await?.of(&wiki).seen, None);

    // Nor is a finished job all there is, while the rest is unknown.
    let job = ContainerSample {
        name: "wiki-ab12cd-migrate".into(),
        restart_policy: "no".into(),
        ..of_wiki("exited")
    };
    for _ in 0..3 {
        look(&nas, sample(40, &[untold("running"), job.clone()])).await?;
    }
    assert_eq!(told().await?, []);

    // What was known to be broken still is.
    look(&nas, sample(40, &[of_wiki("exited")])).await?;
    look(&nas, sample(40, &[untold("exited")])).await?;
    assert_eq!(HealthProblem::query().count().await?, 1);
    look(&nas, sample(40, &[of_wiki("exited")])).await?;
    assert_eq!(told().await?, [one("failed", "wiki-ab12cd-web is down on nas")]);

    Ok(())
}

#[laravel::test]
async fn trouble_that_comes_and_goes_is_told_once_more_and_then_left_alone(_app: Application) -> laravel::Result<()> {
    let nas = server("nas").await?;
    service(&nas, "Wiki").await?;
    let down = one("failed", "wiki-ab12cd-web is down on nas");
    let looks = async |states: &[&str]| -> laravel::Result<()> {
        for state in states {
            look(&nas, sample(40, &[of_wiki(state)])).await?;
        }
        Ok(())
    };

    for _ in 0..4 {
        looks(&["exited", "exited", "running"]).await?;
    }
    assert_eq!(told().await?, std::slice::from_ref(&down));

    for _ in 0..6 {
        looks(&["running", "running", "exited", "exited"]).await?;
    }
    let up = one("running", "wiki-ab12cd-web runs again on nas");
    let again = one("failed", "wiki-ab12cd-web is down on nas again");
    assert_eq!(told().await?, [down.clone(), up.clone(), again.clone()]);

    looks(&["running"; 11]).await?;
    assert_eq!(told().await?.len(), 3);
    looks(&["running"]).await?;
    assert_eq!(told().await?, [down.clone(), up.clone(), again, up]);
    // After that it is a new problem.
    looks(&["exited", "exited"]).await?;
    assert_eq!(told().await?.last(), Some(&down));

    Ok(())
}

#[laravel::test]
async fn a_server_that_answered_once_in_between_is_still_shown_as_unreachable(
    _app: Application,
) -> laravel::Result<()> {
    let nas = server("nas").await?;
    look(&nas, silence()).await?;
    look(&nas, silence()).await?;
    look(&nas, sample(40, &[])).await?;
    assert_ne!(Server::find_or_fail(nas.id).await?.status, "unreachable");

    look(&nas, silence()).await?;
    assert_eq!(Server::find_or_fail(nas.id).await?.status, "unreachable");
    assert_eq!(told().await?.len(), 1);

    Ok(())
}

#[laravel::test]
async fn a_service_whose_only_container_ended_for_good_is_down(_app: Application) -> laravel::Result<()> {
    let nas = server("nas").await?;
    let wiki = service(&nas, "Wiki").await?;
    let ended = |policy: &str, exit_code| ContainerSample {
        restart_policy: policy.into(),
        exit_code,
        ..of_wiki("exited")
    };
    let job = ContainerSample {
        name: "wiki-ab12cd-migrate".into(),
        ..ended("no", 0)
    };

    // A finished job beside a running container is as it should be.
    for _ in 0..3 {
        look(&nas, sample(40, &[of_wiki("running"), job.clone()])).await?;
    }
    assert_eq!(told().await?, []);
    assert_eq!(LiveStatuses::load().await?.of(&wiki).status, "running");

    look(&nas, sample(40, &[ended("no", 1), job.clone()])).await?;
    look(&nas, sample(40, &[ended("on-failure", 0), job.clone()])).await?;
    look(&nas, sample(40, &[ended("no", 1), job])).await?;
    assert_eq!(told().await?, [one("failed", "Wiki is down on nas")]);
    let shown = LiveStatuses::load().await?.of(&wiki);
    assert_eq!(shown.status, "down");
    assert_eq!(shown.seen.unwrap().detail.as_deref(), Some("web, migrate"));

    Ok(())
}

#[laravel::test]
async fn what_a_failed_deploy_left_running_is_still_watched(_app: Application) -> laravel::Result<()> {
    let nas = server("nas").await?;
    let mut wiki = service(&nas, "Wiki").await?;
    update!(wiki {
        status: "failed",
        updated_at: laravel::now().timestamp() - 1.hour()
    })
    .await?;

    // Broken by that deploy, which was told already.
    for _ in 0..3 {
        look(&nas, sample(40, &[of_wiki("exited")])).await?;
    }
    assert_eq!(told().await?, []);

    look(&nas, sample(40, &[of_wiki("running")])).await?;
    // The next deploy fails too, and takes it down.
    update!(wiki {
        updated_at: laravel::now().timestamp() + 1.minute()
    })
    .await?;
    for _ in 0..3 {
        look(&nas, sample(40, &[of_wiki("exited")])).await?;
    }
    assert_eq!(told().await?, []);

    update!(wiki {
        updated_at: laravel::now().timestamp() - 1.hour()
    })
    .await?;
    look(&nas, sample(40, &[of_wiki("running")])).await?;
    for _ in 0..3 {
        look(&nas, sample(40, &[of_wiki("exited")])).await?;
    }
    assert_eq!(told().await?, [one("failed", "wiki-ab12cd-web is down on nas")]);

    Ok(())
}

#[laravel::test]
async fn an_engine_that_does_not_answer_is_not_a_dead_machine(_app: Application) -> laravel::Result<()> {
    let mut nas = server("nas").await?;
    update!(nas { runtime: "docker" }).await?;
    service(&nas, "Wiki").await?;
    let broken = || {
        sample(40, &[]).map(|sample| Sample {
            containers: Err("permission denied".into()),
            ..sample
        })
    };

    look(&nas, broken()).await?;
    look(&nas, broken()).await?;

    assert_eq!(told().await?, [one("failed", "Docker doesn't answer on nas")]);
    assert_eq!(Server::find_or_fail(nas.id).await?.status, "ready");

    Ok(())
}

#[laravel::test]
async fn samples_make_a_history_and_only_the_last_keeps_its_containers(_app: Application) -> laravel::Result<()> {
    let nas = server("nas").await?;
    health_watch::record(
        None,
        &engine(),
        sample(10, &[container("here", "running")]),
        laravel::now().timestamp(),
    )
    .await?;
    look(&nas, sample(40, &[container("a", "running")])).await?;
    look(&nas, silence()).await?;
    look(&nas, sample(42, &[container("b", "running")])).await?;

    let history = ServerSample::recent(Some(nas.id), 24).await?;
    let disks: Vec<_> = history.iter().map(|s| (s.reachable, s.disk_used_bytes)).collect();
    assert_eq!(
        disks,
        [
            (true, Some(40_000_000_000)),
            (false, None),
            (true, Some(42_000_000_000))
        ]
    );
    assert_eq!(history.iter().filter(|s| s.containers.is_some()).count(), 1);
    let last = async |id| -> laravel::Result<String> {
        let sample = ServerSample::last_with_containers(id).await?.unwrap();
        Ok(sample.containers.unwrap().0[0].name.clone())
    };
    assert_eq!(last(Some(nas.id)).await?, "b");
    assert_eq!(last(None).await?, "here");

    nas.delete().await?;
    assert_eq!(ServerSample::query().count().await?, 1);

    Ok(())
}

#[laravel::test]
async fn a_certificate_that_was_not_renewed_is_told_before_it_ends(_app: Application) -> laravel::Result<()> {
    let in_days = |days: i64| Some(Timestamp::now() + (days * 24 + 1).hours());
    let mut wildcard = create!(Certificate {
        name: "wildcard-example.com",
        kind: "wildcard",
        domains: "*.example.com",
        cert_pem: "PEM",
        key_pem: "KEY",
        expires_at: in_days(9),
        error: Some("Cloudflare refused the token".to_owned()),
    })
    .await?;
    create!(Certificate {
        name: "acme-account",
        kind: "account",
        domains: "",
        cert_pem: "",
        key_pem: "KEY",
    })
    .await?;

    for _ in 0..3 {
        health_watch::check_certificates().await?;
    }
    assert_eq!(
        told().await?,
        [one("expiring", "The certificate for *.example.com expires in 9 days")]
    );

    update!(wildcard {
        expires_at: in_days(89)
    })
    .await?;
    health_watch::check_certificates().await?;
    health_watch::check_certificates().await?;
    assert_eq!(
        told().await?.last(),
        Some(&one("valid", "The certificate for *.example.com was renewed"))
    );

    Ok(())
}

fn finished(kind: OperationKind, outcome: Outcome, summary: &str) -> OperationFinished {
    OperationFinished {
        kind,
        subject: Some(Uuid::nil()),
        outcome,
        summary: summary.into(),
    }
}

#[laravel::test]
async fn failed_and_partial_operations_are_told_and_good_ones_are_not(app: Application) -> laravel::Result<()> {
    for event in [
        finished(OperationKind::Deploy, Outcome::Succeeded, "Wiki: deploy finished"),
        finished(
            OperationKind::Deploy,
            Outcome::Failed,
            "Wiki: deploy failed: clone of https://me:t0ken@git.lan/wiki failed",
        ),
        finished(
            OperationKind::DatabaseBackup,
            Outcome::Partial,
            "wiki-db: backup finished, but garage is full",
        ),
        OperationFinished {
            subject: None,
            ..finished(
                OperationKind::HubBackup,
                Outcome::Failed,
                "The hub: backup failed: no space left",
            )
        },
    ] {
        app.listener(notify_about_operation, event).await?;
    }

    assert_eq!(
        told().await?,
        [
            one("failed", "Wiki: deploy failed"),
            one("partial", "wiki-db: backup left something out"),
            one("failed", "The hub: backup failed"),
        ]
    );
    let all = Notification::query().order_by(Notification::id.asc()).get().await?;
    assert_eq!(all[0].body.as_deref(), Some("clone of https://git.lan/wiki failed"));
    assert_eq!(all[0].path, Some(format!("/services/{}", Uuid::nil())));
    assert_eq!((all[0].kind, all[1].kind), (Kind::Deploys, Kind::Backups));
    assert_eq!(all[2].path.as_deref(), Some("/backups"));

    Ok(())
}

#[laravel::test]
async fn a_deploy_the_hub_lost_is_noticed_without_a_page_view(app: Application) -> laravel::Result<()> {
    let nas = server("nas").await?;
    let wiki = service(&nas, "Wiki").await?;
    let mut lost = deploys_row(&wiki, "running").await?;
    update!(lost {
        heartbeat_at: laravel::now().timestamp() - 1.hour()
    })
    .await?;

    app::console::recover_operations().await?;

    lost.refresh().await?;
    assert_eq!(lost.status, "failed");
    assert!(!deploys::busy(&wiki).await?);
    let _ = app;

    Ok(())
}

fn trouble() -> Message {
    Message {
        kind: Kind::Servers,
        status: "unreachable",
        title: "nas is unreachable".into(),
        body: Some("Connection timed out".into()),
        path: Some("/servers/1".into()),
    }
}

const CHANNELS: &str = "/notifications?tab=channels";

/// Adds a channel through the form, as a person would.
async fn channel(app: &Application, session: &TestResponse, form: Value) -> laravel::Result<NotificationChannel> {
    let before = NotificationChannel::query().count().await?;
    app.post("/settings/notification-channels")
        .with_cookies_from(session)
        .json(form)
        .await
        .assert_redirect_to(CHANNELS);
    assert_eq!(NotificationChannel::query().count().await?, before + 1);

    Ok(NotificationChannel::query()
        .order_by(NotificationChannel::id.desc())
        .first()
        .await?
        .unwrap())
}

fn ntfy() -> Value {
    json!({
        "name": "Phone", "kind": "ntfy", "events": ["servers"],
        "url": "https://ntfy.home.test/", "topic": "hub-topic", "token": "tk_secret",
    })
}

fn page_url() -> String {
    format!("{}/servers/1", laravel::config().app.url.trim_end_matches('/'))
}

#[laravel::test]
async fn ntfy_gets_the_message_as_json_at_its_root(app: Application) -> laravel::Result<()> {
    let http = client::fake()
        .prevent_stray_requests()
        .with("https://ntfy.home.test*", 200);
    let session = unlocked(&app).await?;
    channel(&app, &session, ntfy()).await?;

    notifications::send(trouble()).await?;

    let click = page_url();
    http.assert_sent(|request| {
        let sent = request.data();
        request.url().trim_end_matches('/') == "https://ntfy.home.test"
            && request.has_header("authorization", "Bearer tk_secret")
            && sent["topic"] == "hub-topic"
            && sent["title"] == "nas is unreachable"
            && sent["message"] == "Connection timed out"
            && sent["priority"] == 4
            && sent["click"] == click.as_str()
    });

    Ok(())
}

#[laravel::test]
async fn telegram_gets_the_message_in_the_right_chat(app: Application) -> laravel::Result<()> {
    let http = client::fake()
        .prevent_stray_requests()
        .with("https://api.telegram.org/*", json!({ "ok": true }));
    let session = unlocked(&app).await?;
    channel(
        &app,
        &session,
        json!({
            "name": "Bot", "kind": "telegram", "events": ["servers"],
            "token": BOT, "chat_id": "-100123", "thread_id": 7,
        }),
    )
    .await?;

    notifications::send(trouble()).await?;

    let text = format!("nas is unreachable\nConnection timed out\n{}", page_url());
    http.assert_sent(|request| {
        let sent = request.data();
        request.url() == format!("https://api.telegram.org/bot{BOT}/sendMessage")
            && sent["chat_id"] == "-100123"
            && sent["message_thread_id"] == 7
            && sent["text"] == text.as_str()
    });

    Ok(())
}

#[laravel::test]
async fn discord_gets_an_embed_that_mentions_nobody(app: Application) -> laravel::Result<()> {
    let http = client::fake()
        .prevent_stray_requests()
        .with("https://discord.com/*", 204);
    let session = unlocked(&app).await?;
    channel(
        &app,
        &session,
        json!({ "name": "Discord", "kind": "discord", "events": ["servers"], "url": DISCORD }),
    )
    .await?;

    notifications::send(trouble()).await?;

    http.assert_sent(|request| {
        let sent = request.data();
        request.url() == DISCORD
            && sent["embeds"][0]["title"] == "nas is unreachable"
            && sent["embeds"][0]["description"] == "Connection timed out"
            && sent["allowed_mentions"]["parse"] == json!([])
    });

    Ok(())
}

#[laravel::test]
async fn a_webhook_gets_every_field_and_its_token(app: Application) -> laravel::Result<()> {
    let http = client::fake()
        .prevent_stray_requests()
        .with("http://192.168.0.5:5678/*", 200);
    let session = unlocked(&app).await?;
    channel(
        &app,
        &session,
        json!({
            "name": "n8n", "kind": "webhook", "events": ["servers"],
            "url": "http://192.168.0.5:5678/hook/abc", "token": "letmein",
        }),
    )
    .await?;

    let notification = notifications::send(trouble()).await?;

    http.assert_sent(|request| {
        let sent = request.data();
        request.has_header("authorization", "Bearer letmein")
            && sent["id"] == notification.uuid.to_string()
            && sent["kind"] == "servers"
            && sent["status"] == "unreachable"
            && sent["title"] == "nas is unreachable"
            && sent["url"] == page_url()
    });

    Ok(())
}

#[laravel::test]
async fn a_channel_gets_only_what_it_asked_for_and_nothing_while_it_is_off(app: Application) -> laravel::Result<()> {
    let http = client::fake();
    let session = unlocked(&app).await?;
    let mut phone = channel(&app, &session, ntfy()).await?;

    notifications::send(Message {
        kind: Kind::Backups,
        ..trouble()
    })
    .await?;
    update!(phone { enabled: false }).await?;
    notifications::send(trouble()).await?;

    http.assert_nothing_sent();
    assert_eq!(told().await?.len(), 2);

    Ok(())
}

/// Whatever the hub keeps or shows about a refusal must not hold what opens the channel.
fn assert_hides(text: &str) {
    for secret in ["tk_secret", "hub-topic", BOT, "s3cret-part", "letmein"] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }
}

#[laravel::test]
async fn a_dead_channel_holds_nobody_up_and_shows_no_secret(app: Application) -> laravel::Result<()> {
    let http: HttpFake = client::fake()
        .with(
            "https://ntfy.home.test*",
            client::response()
                .status(403)
                .json(json!({ "error": "tk_secret may not write to hub-topic" })),
        )
        .with("https://api.telegram.org/*", client::failed_connection())
        .with("https://discord.com/*", 302)
        .with("*", 200);
    let session = unlocked(&app).await?;
    let phone = channel(&app, &session, ntfy()).await?;
    let bot = channel(
        &app,
        &session,
        json!({ "name": "Bot", "kind": "telegram", "events": ["servers"], "token": BOT, "chat_id": "7" }),
    )
    .await?;
    let discord = channel(
        &app,
        &session,
        json!({ "name": "Discord", "kind": "discord", "events": ["servers"], "url": DISCORD }),
    )
    .await?;
    let hook = channel(
        &app,
        &session,
        json!({ "name": "Hook", "kind": "webhook", "events": ["servers"], "url": "https://hook.test/letmein" }),
    )
    .await?;

    notifications::send(trouble()).await?;
    http.assert_sent_count(4);

    let error = async |channel: &NotificationChannel| -> laravel::Result<Option<String>> {
        Ok(NotificationChannel::find_or_fail(channel.id).await?.last_error)
    };
    assert_eq!(
        error(&phone).await?.as_deref(),
        Some("It answered 403: [hidden] may not write to [hidden]")
    );
    assert!(error(&bot).await?.unwrap().contains("could not connect"));
    assert!(error(&discord).await?.unwrap().contains("redirect"));
    assert_eq!(error(&hook).await?, None);

    let page = app.get("/notifications").with_cookies_from(&session).await;
    page.assert_inertia().has_count("channels", 4);
    assert_hides(&page.text());
    app.get("/settings/notifications")
        .with_cookies_from(&session)
        .await
        .assert_redirect_to(CHANNELS);
    let stored = laravel::db::table("notification_channels")
        .select(["settings"])
        .get::<(String,)>()
        .await?;
    stored.iter().for_each(|(settings,)| assert_hides(settings));

    Ok(())
}

#[laravel::test]
async fn what_did_not_arrive_is_sent_again_later(app: Application) -> laravel::Result<()> {
    let http = client::fake().with(
        "https://ntfy.home.test*",
        client::sequence().push(client::failed_connection()).push(200),
    );
    let session = unlocked(&app).await?;
    channel(&app, &session, ntfy()).await?;
    notifications::send(trouble()).await?;

    // Too soon.
    notifications::retry().await?;
    http.assert_sent_count(1);

    let mut delivery = NotificationDelivery::query().first().await?.unwrap();
    update!(delivery {
        updated_at: laravel::now().timestamp() - 5.minutes()
    })
    .await?;
    notifications::retry().await?;
    notifications::retry().await?;

    http.assert_sent_count(2);
    delivery.refresh().await?;
    assert!(delivery.sent_at.is_some() && delivery.error.is_none());
    assert_eq!(delivery.attempts, 2);

    Ok(())
}

#[laravel::test]
async fn a_recovery_never_overtakes_its_alert_and_a_late_message_says_when_it_is_from(
    app: Application,
) -> laravel::Result<()> {
    let http = client::fake().with(
        "https://ntfy.home.test*",
        client::sequence()
            .push(client::failed_connection())
            .push(client::failed_connection())
            .push(client::failed_connection())
            .push(200)
            .push(200)
            .push(200),
    );
    let session = unlocked(&app).await?;
    channel(&app, &session, ntfy()).await?;
    let recovery = || Message {
        status: "connected",
        title: "nas answers again".into(),
        body: None,
        ..trouble()
    };
    let titles = || -> Vec<String> {
        http.sent()
            .iter()
            .map(|request| request.data()["title"].as_str().unwrap().to_owned())
            .collect()
    };

    notifications::send(trouble()).await?;
    app.travel(3.minutes());
    notifications::retry().await?;
    app.travel(1.hour());
    // Something new is a reason to try at once, but the alert goes first and fails again.
    notifications::send(recovery()).await?;
    assert_eq!(titles(), ["nas is unreachable"; 3]);
    notifications::retry().await?;
    http.assert_sent_count(3);

    app.travel(10.minutes());
    notifications::retry().await?;
    assert_eq!(titles()[3..], ["nas is unreachable", "nas answers again"]);
    http.assert_sent(|request| {
        let text = request.data()["message"].as_str().unwrap_or_default().to_owned();
        text.starts_with("Connection timed out\nThis is from ")
    });

    notifications::send(trouble()).await?;
    http.assert_sent_count(6);
    assert_eq!(
        NotificationDelivery::query()
            .filter(NotificationDelivery::sent_at.is_null())
            .count()
            .await?,
        0
    );

    Ok(())
}

#[laravel::test]
async fn a_text_no_service_would_take_is_sent_shortened(app: Application) -> laravel::Result<()> {
    let http = client::fake().with("https://ntfy.home.test*", 200);
    let session = unlocked(&app).await?;
    channel(&app, &session, ntfy()).await?;

    let notification = notifications::send(Message {
        body: Some("ж".repeat(5000)),
        ..trouble()
    })
    .await?;
    assert_eq!(notification.body.unwrap().chars().count(), 5000);
    http.assert_sent(|request| request.data()["message"].as_str().unwrap().len() < 4096);

    Ok(())
}

#[laravel::test]
async fn a_channel_that_comes_back_after_days_does_not_send_what_is_long_over(app: Application) -> laravel::Result<()> {
    let http = client::fake().with(
        "https://ntfy.home.test*",
        client::sequence().push(client::failed_connection()).push(200),
    );
    let session = unlocked(&app).await?;
    let mut phone = channel(&app, &session, ntfy()).await?;
    notifications::send(trouble()).await?;
    update!(phone { enabled: false }).await?;

    app.travel(3.days());
    update!(phone { enabled: true }).await?;
    notifications::retry().await?;
    http.assert_sent_count(1);
    // Nor does it hold up what is new.
    notifications::send(trouble()).await?;
    http.assert_sent_count(2);

    Ok(())
}

#[laravel::test]
async fn a_channel_that_is_off_can_be_edited_and_stays_off(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let mut phone = channel(&app, &session, ntfy()).await?;
    update!(phone { enabled: false }).await?;

    // What the form sends: untouched secrets are empty.
    app.put(format!("/settings/notification-channels/{}", phone.uuid))
        .with_cookies_from(&session)
        .json(json!({
            "name": "Tablet", "kind": "ntfy", "events": ["servers"],
            "url": "https://ntfy.home.test", "topic": "", "token": "", "enabled": false,
        }))
        .await
        .assert_redirect_to(CHANNELS);

    phone.refresh().await?;
    assert_eq!((phone.name.as_str(), phone.enabled), ("Tablet", false));

    Ok(())
}

#[laravel::test]
async fn the_test_button_says_how_it_went(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with(
        "https://ntfy.home.test*",
        client::sequence()
            .push(200)
            .push(client::response().status(401).json(json!({ "error": "unauthorized" }))),
    );
    let session = unlocked(&app).await?;
    let phone = channel(&app, &session, ntfy()).await?;
    let url = format!("/settings/notification-channels/{}/tests", phone.uuid);

    app.post(&url).with_cookies_from(&session).await.assert_redirect();
    let tried = NotificationChannel::find_or_fail(phone.id).await?;
    assert!(tried.last_sent_at.is_some() && tried.last_error.is_none());

    app.post(&url).with_cookies_from(&session).await.assert_redirect();
    assert_eq!(
        NotificationChannel::find_or_fail(phone.id).await?.last_error.as_deref(),
        Some("It answered 401: unauthorized")
    );
    // A test is not an event.
    assert_eq!(Notification::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn an_edit_keeps_secrets_only_for_the_address_they_belong_to(app: Application) -> laravel::Result<()> {
    let http = client::fake();
    let session = unlocked(&app).await?;
    let phone = channel(&app, &session, ntfy()).await?;
    let put = async |form: Value| {
        app.put(format!("/settings/notification-channels/{}", phone.uuid))
            .with_cookies_from(&session)
            .json(form)
            .await
    };

    put(json!({
        "name": "Tablet", "kind": "ntfy", "events": ["servers", "disks"],
        "url": "https://ntfy.home.test", "enabled": true,
    }))
    .await
    .assert_redirect_to(CHANNELS);
    notifications::send(trouble()).await?;
    http.assert_sent(|request| {
        request.data()["topic"] == "hub-topic" && request.has_header("authorization", "Bearer tk_secret")
    });

    let elsewhere = json!({
        "name": "Tablet", "kind": "ntfy", "events": ["servers"], "url": "https://evil.test", "enabled": true,
    });
    put(elsewhere.clone()).await.assert_redirect();
    assert_eq!(
        NotificationChannel::find_or_fail(phone.id).await?.address,
        "ntfy.home.test"
    );

    let mut with_topic = elsewhere;
    with_topic["topic"] = "other".into();
    put(with_topic).await.assert_redirect_to(CHANNELS);
    notifications::send(trouble()).await?;
    http.assert_sent(|request| request.url().contains("evil.test") && request.header("authorization").is_none());

    Ok(())
}

#[laravel::test]
async fn a_channel_that_cannot_work_is_refused(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let form = |changes: Value| {
        let mut form = json!({ "name": "X", "kind": "webhook", "events": ["servers"], "url": "https://a.test/x" });
        form.as_object_mut()
            .unwrap()
            .extend(changes.as_object().unwrap().clone());
        form
    };

    for refused in [
        form(json!({ "events": [] })),
        form(json!({ "events": ["everything"] })),
        form(json!({ "url": "file:///etc/passwd" })),
        form(json!({ "url": "https://me:pass@a.test/" })),
        form(json!({ "kind": "discord", "url": "https://discord.com.evil.test/api/webhooks/1/2" })),
        form(json!({ "kind": "telegram", "token": "1:a/../x", "chat_id": "1" })),
        form(json!({ "kind": "telegram", "token": BOT })),
        form(json!({ "kind": "ntfy", "url": "https://ntfy.sh" })),
        form(json!({ "kind": "pigeon" })),
    ] {
        app.post("/settings/notification-channels")
            .with_cookies_from(&session)
            .json(refused.clone())
            .await;
        assert_eq!(NotificationChannel::query().count().await?, 0, "{refused}");
    }

    Ok(())
}

#[laravel::test]
async fn each_account_has_its_own_mark_of_what_it_read(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let first = notifications::send(trouble()).await?;
    notifications::send(trouble()).await?;
    let bell = async || -> laravel::Result<Value> {
        Ok(app
            .get("/notifications/recent")
            .with_cookies_from(&session)
            .await
            .assert_ok()
            .json())
    };

    assert_eq!(bell().await?["unread"], 2);
    app.post("/notifications/reads")
        .with_cookies_from(&session)
        .json(json!({ "through": first.uuid }))
        .await
        .assert_no_content();
    let seen = bell().await?;
    assert_eq!(seen["unread"], 1);
    let page = app.get("/notifications").with_cookies_from(&session).await;
    page.assert_inertia()
        .equals(
            "notifications.1.day",
            lists::day_of(first.created_at, &TimeZone::system()),
        )
        .equals("notifications.1.unread", false);
    assert_eq!(
        (&seen["latest"][0]["unread"], &seen["latest"][1]["unread"]),
        (&json!(true), &json!(false))
    );

    let other = create!(User {
        name: "Olha",
        email: "olha@example.test",
        password: "correct-horse"
    })
    .await?;
    assert_eq!(other.notifications_read, None);

    Ok(())
}

#[laravel::test]
async fn a_locked_session_learns_nothing(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    notifications::send(trouble()).await?;
    app.delete("/unlock").with_cookies_from(&session).await;

    let answer = app.get("/notifications/recent").with_cookies_from(&session).await;
    answer.assert_forbidden();
    let home = app.get("/").with_cookies_from(&session).await;
    home.assert_ok();
    assert!(!home.text().contains("nas is unreachable"));

    Ok(())
}

#[laravel::test]
async fn a_dead_container_corrects_its_services_status_on_every_page(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let nas = server("nas").await?;
    let wiki = service(&nas, "Wiki").await?;
    let shows = async |url: String, at: &str, status: &str| {
        app.get(url)
            .with_cookies_from(&session)
            .await
            .assert_ok()
            .assert_inertia()
            .equals(&format!("{at}.status"), status);
    };
    let service_page = format!("/services/{}", wiki.uuid);
    let db = |state| ContainerSample {
        name: "wiki-ab12cd-db".into(),
        ..of_wiki(state)
    };
    let looping = |state, restarts| ContainerSample {
        restarts,
        ..of_wiki(state)
    };

    // Before the first look, what the deploy left is all there is.
    shows(service_page.clone(), "service", "running").await;

    for (containers, status, detail) in [
        (vec![of_wiki("running"), db("running")], "running", None),
        (
            vec![of_wiki("exited"), db("running")],
            "partial",
            Some("1 of 2 containers in trouble (web)"),
        ),
        (vec![of_wiki("exited"), db("exited")], "down", Some("web, db")),
        // The engine starts it over and over, whatever the others do.
        (vec![of_wiki("restarting"), db("running")], "restarting", Some("web")),
        (vec![of_wiki("restarting"), db("exited")], "down", Some("web, db")),
        // Podman never says so: between two starts it is up or has ended.
        (vec![looping("running", 0), db("running")], "running", None),
        (vec![looping("running", 40), db("running")], "restarting", Some("web")),
        (vec![looping("stopped", 80), db("running")], "restarting", Some("web")),
        (vec![looping("exited", 120), db("running")], "restarting", Some("web")),
        // It gave up.
        (
            vec![looping("exited", 120), db("running")],
            "partial",
            Some("1 of 2 containers in trouble (web)"),
        ),
        (vec![], "missing", Some("none of its containers exist any more")),
    ] {
        look(&nas, sample(40, &containers)).await?;
        app.get(&service_page)
            .with_cookies_from(&session)
            .await
            .assert_ok()
            .assert_inertia()
            .equals("service.status", status)
            .equals("service.seen.detail", json!(detail));
        app.get("/")
            .with_cookies_from(&session)
            .await
            .assert_ok()
            .assert_inertia()
            .equals("overview.running", i64::from(status == "running"))
            .equals("overview.failed", i64::from(status != "running"));
    }
    shows("/projects".into(), "projects.0.services.0", "missing").await;
    let project = Project::query().first().await?.unwrap();
    shows(format!("/projects/{}", project.uuid), "services.0", "missing").await;
    // Only what is shown changes: the row is the deploys' to write.
    assert_eq!(Service::find_or_fail(wiki.id).await?.status, "running");

    Ok(())
}

#[laravel::test]
async fn a_new_name_and_look_leave_a_dead_service_down(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let nas = server("nas").await?;
    let wiki = service(&nas, "Wiki").await?;
    let page = format!("/services/{}", wiki.uuid);
    // The first visit gives a service its .internal name, which counts as a change of what runs...
    app.get(&page).with_cookies_from(&session).await.assert_ok();
    let wiki = Service::find_or_fail(wiki.id).await?;
    look(&nas, sample(40, &[of_wiki("exited")])).await?;
    let save = |fields: &'static [(&'static str, &'static str)]| {
        app.put(format!("{page}/details"))
            .with_cookies_from(&session)
            .from(&page)
            .form(fields)
    };

    save(&[
        ("name", "Notes"),
        ("summary", "Recipes"),
        ("icon", "https://example.com/a.png"),
        ("color", "blue"),
    ])
    .await
    .assert_redirect_to(&page);
    app.get(&page)
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals("service.status", "down")
        .equals("service.name", "Notes")
        .equals("service.summary", "Recipes")
        .equals("service.icon", "https://example.com/a.png")
        .equals("service.color", "blue")
        .equals("service.app_name", wiki.app_name.as_str());
    assert_eq!(Service::find_or_fail(wiki.id).await?.updated_at, wiki.updated_at);

    save(&[("name", ""), ("icon", "repo:icon.png"), ("color", "orange")])
        .await
        .assert_redirect_back_with_errors(&["name", "icon", "color"]);

    Ok(())
}

#[laravel::test]
async fn an_old_look_says_how_old_and_one_from_before_a_deploy_says_nothing(_app: Application) -> laravel::Result<()> {
    let nas = server("nas").await?;
    let mut wiki = service(&nas, "Wiki").await?;
    look(&nas, sample(40, &[of_wiki("exited")])).await?;
    let hours_ago = |hours: i64| laravel::now().timestamp() - hours.hours();
    ServerSample::query().update().created_at(hours_ago(3)).await?;

    // Deployed since: the container it saw is gone.
    let shown = LiveStatuses::load().await?.of(&wiki);
    assert_eq!((shown.status.as_str(), shown.seen), ("running", None));

    update!(wiki {
        updated_at: hours_ago(5)
    })
    .await?;
    let shown = LiveStatuses::load().await?.of(&wiki);
    assert_eq!(shown.status, "down");
    assert!(shown.seen.unwrap().stale);

    Ok(())
}

#[laravel::test]
async fn a_dead_database_is_shown_as_down_where_it_is_listed(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let nas = server("nas").await?;
    let project = create!(Project { name: "Lab" }).await?;
    let database = create!(Database {
        project: &project,
        server_id: Some(nas.id),
        name: "shop",
        engine: "postgres",
        version: Some("17".to_owned()),
        container: "shop-ab12cd",
        status: "running",
        database_name: Some("shop".to_owned()),
        username: Some("shop".to_owned()),
        password: Some("secret".to_owned()),
    })
    .await?;
    let gone = ContainerSample {
        database: Some("shop-ab12cd".into()),
        ..container("shop-ab12cd", "exited")
    };
    look(&nas, sample(40, &[gone])).await?;

    for (url, at) in [
        (format!("/databases/{}", database.uuid), "database"),
        (format!("/projects/{}", project.uuid), "databases.0"),
        (format!("/servers/{}", nas.uuid), "hosted.0"),
    ] {
        app.get(url)
            .with_cookies_from(&session)
            .await
            .assert_ok()
            .assert_inertia()
            .equals(&format!("{at}.status"), "down")
            .equals(&format!("{at}.seen.detail"), json!(null));
    }

    Ok(())
}

#[laravel::test]
async fn a_server_shows_its_latest_figures_and_the_last_day(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let nas = server("nas").await?;
    look(&nas, sample(40, &[])).await?;
    look(&nas, silence()).await?;

    app.get("/servers")
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("servers.0.cpu_percent", 12)
        .equals("servers.0.disk_used_bytes", 40_000_000_000_i64)
        .equals("servers.0.sample_error", "ssh failed: connection timed out");
    app.get(format!("/servers/{}", nas.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("looks.0.memory", 40)
        .equals("looks.0.disk", 40)
        .equals("looks.1.cpu", json!(null));

    Ok(())
}
