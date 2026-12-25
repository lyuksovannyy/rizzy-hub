//! Deploys a real two-service stack with the local `podman`. Needs Podman and network access
//! to Docker Hub, so it only runs on request: `cargo test -p hub-ops -- --ignored`.

use std::collections::BTreeMap;

use hub_ops::compose::{remove_steps, stop_steps};
use hub_ops::{Containers, Stack, Step};

mod common;

const COMPOSE: &str = r#"
services:
  db:
    image: docker.io/library/alpine:3
    command: sh -c "echo $GREETING > /data/hello && exec sleep 600"
    environment:
      GREETING: ${GREETING}
    volumes: [data:/data]
  web:
    image: docker.io/library/alpine:3
    command: ["sh", "-c", "until ping -c1 db; do sleep 1; done; exec sleep 600"]
    depends_on: [db]
volumes:
  data:
"#;

async fn run(podman: &Containers, steps: &[Step]) {
    for step in steps {
        if let Err(error) = podman.step(step).await
            && !step.may_fail
        {
            panic!("{}: {error}", step.title);
        }
    }
}

async fn names(podman: &Containers, stack: &str) -> Vec<String> {
    let mut names: Vec<_> = podman
        .stack_containers(stack)
        .await
        .unwrap()
        .into_iter()
        .map(|c| c.name)
        .collect();
    names.sort();
    names
}

#[tokio::test]
#[ignore]
async fn a_stack_deploys_redeploys_stops_and_goes_away() {
    let podman = common::engine();
    let env = BTreeMap::from([("GREETING".to_owned(), "hi there".to_owned())]);
    let mut stack = Stack::parse("rizzy-it-stack", COMPOSE, &env).unwrap();
    stack.runtime = podman.runtime();

    run(&podman, &stack.deploy_steps(&[])).await;
    assert_eq!(
        names(&podman, &stack.name).await,
        ["rizzy-it-stack-db", "rizzy-it-stack-web"]
    );

    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    let logs = podman.logs("rizzy-it-stack-web", 20).await.unwrap();
    assert!(
        logs.contains("bytes from"),
        "web reaches db by its service name: {logs}"
    );

    let existing = names(&podman, &stack.name).await;
    let mut smaller = Stack::parse(
        "rizzy-it-stack",
        "services: {db: {image: docker.io/library/alpine:3, command: sleep 600}}",
        &env,
    )
    .unwrap();
    smaller.runtime = podman.runtime();
    run(&podman, &smaller.deploy_steps(&existing)).await;
    assert_eq!(
        names(&podman, &stack.name).await,
        ["rizzy-it-stack-db"],
        "a dropped service is removed"
    );

    let existing = names(&podman, &stack.name).await;
    run(&podman, &stop_steps(&existing)).await;
    let containers = podman.stack_containers(&stack.name).await.unwrap();
    assert!(containers.iter().all(|c| !c.is_running()));

    run(
        &podman,
        &remove_steps(&stack.name, &existing, &["rizzy-it-stack_data".to_owned()]),
    )
    .await;
    assert!(names(&podman, &stack.name).await.is_empty());
}

#[tokio::test]
#[ignore]
async fn a_container_gets_its_environment_as_written() {
    let engine = common::engine();
    let env = BTreeMap::from([
        ("QUOTED".to_owned(), r#" "it's" $HOME \n # "#.to_owned()),
        ("PEM".to_owned(), "-----BEGIN KEY-----\nabc\\n\n".to_owned()),
    ]);
    let compose = r#"
services:
  env:
    image: docker.io/library/alpine:3
    restart: "no"
    command: ["sh", "-c", "printf '%s|' \"$$QUOTED\" \"$$PEM\" \"$$EMPTY\" \"$$PATH\"; env | grep dotted"]
    environment: {QUOTED: "${QUOTED}", PEM: "${PEM}", EMPTY: "", dotted.name: "yes", PATH: "/bin:/usr/bin"}
"#;
    let mut stack = Stack::parse("rizzy-it-env", compose, &env).unwrap();
    stack.runtime = engine.runtime();
    let existing = names(&engine, &stack.name).await;

    run(&engine, &stack.deploy_steps(&existing)).await;
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    let output = engine
        .step(&Step {
            title: "logs".into(),
            args: vec!["logs".into(), "rizzy-it-env-env".into()],
            env: Vec::new(),
            timeout: std::time::Duration::from_secs(30),
            may_fail: false,
            replaces: false,
            finishes: false,
            wait: None,
        })
        .await
        .unwrap();
    run(
        &engine,
        &remove_steps(&stack.name, &["rizzy-it-env-env".to_owned()], &[]),
    )
    .await;

    assert_eq!(
        output,
        format!("{}|{}||/bin:/usr/bin|dotted.name=yes\n", env["QUOTED"], env["PEM"])
    );
}
