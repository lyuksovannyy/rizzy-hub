//! A rollback starts exactly the images an earlier deploy ran, although their name has moved on
//! to newer ones. Needs the local engine: `cargo test -p hub-ops -- --ignored` (Docker with
//! `RIZZY_TEST_RUNTIME=docker`).

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

use hub_ops::compose::{SERVICE_LABEL, remove_steps};
use hub_ops::{Containers, ImageRemoval, Stack};

mod common;

const NAME: &str = "rizzy-probe-w7-rollback";
const IMAGE: &str = "localhost/rizzy-probe-w7-rollback:latest";

/// Builds an image that says `version` and gives it the name every version has.
fn build(engine: &Containers, version: &str) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{NAME}-{}", engine.runtime().program()));
    std::fs::create_dir_all(&dir).unwrap();
    let containerfile = format!("FROM mirror.gcr.io/library/alpine:3\nRUN echo {version} > /version\n");
    std::fs::write(dir.join("Dockerfile"), containerfile).unwrap();
    let built = Command::new(engine.runtime().program())
        .args(["build", "--tag", IMAGE])
        .arg(&dir)
        .output()
        .unwrap();
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
}

fn stack(engine: &Containers) -> Stack {
    let compose = format!("services: {{app: {{image: '{IMAGE}', command: sleep 600}}}}");
    let mut stack = Stack::parse(NAME, &compose, &BTreeMap::new()).unwrap();
    stack.runtime = engine.runtime();
    stack
}

/// Brings the stack up and answers which image each service runs.
async fn start(engine: &Containers, stack: &Stack) -> BTreeMap<String, String> {
    let existing = names(engine).await;
    // The images are only here, so there is nowhere to pull them from.
    let steps = stack.deploy_steps(&existing);
    for step in steps.iter().filter(|step| !step.title.starts_with("Pull ")) {
        if let Err(error) = engine.step(step).await
            && !step.may_fail
        {
            panic!("{}: {error}", step.title);
        }
    }

    let containers = engine.stack_containers(NAME).await.unwrap();
    containers
        .into_iter()
        .map(|container| (container.labels[SERVICE_LABEL].clone(), container.image_id))
        .collect()
}

async fn names(engine: &Containers) -> Vec<String> {
    let containers = engine.stack_containers(NAME).await.unwrap();
    containers.into_iter().map(|container| container.name).collect()
}

#[tokio::test]
#[ignore]
async fn a_pinned_image_runs_after_its_name_moved_on() {
    let engine = common::engine();
    let container = format!("{NAME}-app");

    build(&engine, "good");
    let good = start(&engine, &stack(&engine)).await;
    build(&engine, "bad");
    let bad = start(&engine, &stack(&engine)).await;
    assert_ne!(good["app"], bad["app"]);
    assert_eq!(engine.exec_in(&container, &["cat", "/version"]).await.unwrap(), "bad\n");

    let ids: Vec<String> = good.values().cloned().collect();
    assert!(engine.missing_images(&ids).await.unwrap().is_empty());
    let mut pinned = stack(&engine);
    pinned.pin_images(&good).unwrap();
    assert_eq!(start(&engine, &pinned).await, good);
    assert_eq!(
        engine.exec_in(&container, &["cat", "/version"]).await.unwrap(),
        "good\n"
    );

    for step in remove_steps(NAME, &names(&engine).await, &[]) {
        let _ = engine.step(&step).await;
    }
    assert_eq!(engine.remove_image(&good["app"]).await.unwrap(), ImageRemoval::Removed);
    assert_eq!(engine.missing_images(&ids).await.unwrap(), ids);
    let gone = start(&engine, &stack(&engine)).await;
    assert_eq!(gone, bad, "the name still leads to the newer image");

    for step in remove_steps(NAME, &names(&engine).await, &[]) {
        let _ = engine.step(&step).await;
    }
    assert_eq!(engine.remove_image(&bad["app"]).await.unwrap(), ImageRemoval::Removed);
}
