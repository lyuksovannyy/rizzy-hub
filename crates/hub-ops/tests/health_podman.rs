//! Deploys stacks with health checks and `depends_on` conditions on the local engine. Needs
//! Podman (or Docker with `RIZZY_TEST_RUNTIME=docker`) and network access, so it only runs on
//! request: `cargo test -p hub-ops --test health_podman -- --ignored`.

use std::collections::BTreeMap;

use hub_ops::compose::remove_steps;
use hub_ops::{Containers, Stack, Step};

mod common;

/// Runs a deploy the way the hub does and returns each step's title and output, or the step
/// that failed and why.
async fn deploy(engine: &Containers, stack: &Stack) -> Result<Vec<(String, String)>, (String, String)> {
    let mut done = Vec::new();
    for step in stack.deploy_steps(&[]) {
        match engine.step(&step).await {
            Ok(output) => done.push((step.title.clone(), output.trim().to_owned())),
            Err(_) if step.may_fail => {}
            Err(error) => return Err((step.title.clone(), error.to_string())),
        }
    }
    Ok(done)
}

async fn clean_up(engine: &Containers, stack: &Stack) {
    let containers: Vec<String> = stack.services.iter().map(|s| stack.container_name(&s.name)).collect();
    for step in remove_steps(&stack.name, &containers, &[]) {
        let _ = engine.step(&Step { may_fail: true, ..step }).await;
    }
}

async fn stack(name: &str, yaml: &str, engine: &Containers) -> Stack {
    let mut stack = Stack::parse(name, yaml, &BTreeMap::new()).unwrap();
    stack.runtime = engine.runtime();
    clean_up(engine, &stack).await;
    stack
}

#[tokio::test]
#[ignore]
async fn a_healthy_stack_deploys() {
    let engine = common::engine();
    let stack = stack(
        "rizzy-it-health-ok",
        r#"
services:
  app:
    image: mirror.gcr.io/library/alpine:3
    command: sh -c "sleep 2 && touch /tmp/ready && exec sleep 600"
    healthcheck:
      test: [CMD, test, -f, /tmp/ready]
      interval: 1s
      timeout: 2s
      retries: 30
  migrate:
    image: mirror.gcr.io/library/alpine:3
    command: sh -c "sleep 1 && echo migrated"
    restart: "no"
  web:
    image: mirror.gcr.io/library/alpine:3
    command: sleep 600
    depends_on:
      migrate: {condition: service_completed_successfully}
"#,
        &engine,
    )
    .await;

    let result = deploy(&engine, &stack).await;
    clean_up(&engine, &stack).await;
    let steps = result.unwrap_or_else(|(title, error)| panic!("{title}: {error}"));
    println!("{steps:#?}");

    let output = |title: &str| &steps.iter().find(|(t, _)| t == title).unwrap().1;
    assert!(output("migrate: waiting to finish").starts_with("migrate: finished after"));
    assert!(output("app: waiting to be healthy").starts_with("app: healthy after"));
}

#[tokio::test]
#[ignore]
async fn a_check_that_always_fails_fails_the_deploy_and_names_the_service() {
    let engine = common::engine();
    let stack = stack(
        "rizzy-it-health-bad",
        r#"
services:
  broken:
    image: mirror.gcr.io/library/alpine:3
    command: sleep 600
    healthcheck:
      test: [CMD-SHELL, "echo not listening yet; exit 1"]
      interval: 1s
      timeout: 2s
      retries: 2
"#,
        &engine,
    )
    .await;

    let result = deploy(&engine, &stack).await;
    clean_up(&engine, &stack).await;
    let (title, error) = result.expect_err("an unhealthy service fails the deploy");
    println!("{title}: {error}");

    assert_eq!(title, "broken: waiting to be healthy");
    assert!(error.starts_with("broken turned unhealthy"), "{error}");
    assert!(error.contains("not listening yet"), "{error}");
}

#[tokio::test]
#[ignore]
async fn a_dependent_starts_once_its_dependency_is_healthy() {
    let engine = common::engine();
    let stack = stack(
        "rizzy-it-health-order",
        r#"
services:
  db:
    image: mirror.gcr.io/library/alpine:3
    command: sh -c "sleep 3 && touch /tmp/ready && exec sleep 600"
    healthcheck:
      test: test -f /tmp/ready
      interval: 1s
      retries: 30
  web:
    image: mirror.gcr.io/library/alpine:3
    command: sleep 600
    depends_on:
      db: {condition: service_healthy}
"#,
        &engine,
    )
    .await;

    let result = deploy(&engine, &stack).await;
    let web_started = engine
        .step(&Step {
            title: "web started".into(),
            args: [
                "inspect",
                "--type",
                "container",
                "--format",
                "{{.State.StartedAt}}",
                "rizzy-it-health-order-web",
            ]
            .map(String::from)
            .to_vec(),
            timeout: std::time::Duration::from_secs(30),
            may_fail: false,
            replaces: false,
            finishes: false,
            wait: None,
            env: Vec::new(),
        })
        .await;
    clean_up(&engine, &stack).await;
    let steps = result.unwrap_or_else(|(title, error)| panic!("{title}: {error}"));
    println!("{steps:#?}\nweb started at {web_started:?}");

    let titles: Vec<&str> = steps.iter().map(|(t, _)| t.as_str()).collect();
    let waited = titles.iter().position(|t| *t == "db: waiting to be healthy").unwrap();
    assert!(waited > titles.iter().position(|t| *t == "Start db").unwrap());
    assert!(waited < titles.iter().position(|t| *t == "Start web").unwrap());

    let seconds: u64 = steps[waited]
        .1
        .trim_start_matches("db: healthy after ")
        .trim_end_matches('s')
        .parse()
        .unwrap();
    assert!(
        seconds >= 2,
        "db only turns healthy after about 3s: {}",
        steps[waited].1
    );
    assert!(web_started.is_ok_and(|at| !at.trim().is_empty()));
}
