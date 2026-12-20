//! A redeploy onto a newer image removes the one it replaced, and nothing else. Needs the local
//! engine and network access: `cargo test -p hub-ops -- --ignored` (Docker with
//! `RIZZY_TEST_RUNTIME=docker`).

use std::collections::BTreeMap;
use std::process::Command;

use hub_ops::compose::remove_steps;
use hub_ops::containers::replaced_images;
use hub_ops::{Containers, ImageRemoval, Stack};

mod common;

const OLD: &str = "mirror.gcr.io/library/alpine:3.20";
const NEW: &str = "mirror.gcr.io/library/alpine:3.21";
const UNRELATED: &str = "mirror.gcr.io/library/alpine:3.19";

fn engine_cli(engine: &Containers, args: &[&str]) -> Option<String> {
    let output = Command::new(engine.runtime().program()).args(args).output().unwrap();

    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn image_id(engine: &Containers, image: &str) -> Option<String> {
    engine_cli(engine, &["image", "inspect", "--format", "{{.Id}}", image])
        .map(|id| id.trim_start_matches("sha256:").to_owned())
}

fn exists(engine: &Containers, id: &str) -> bool {
    engine_cli(engine, &["image", "inspect", id]).is_some()
}

/// Deploys `name` on `image` and removes what it replaced, as a deploy from the hub does.
async fn deploy(engine: &Containers, name: &str, image: &str) -> Vec<(String, ImageRemoval)> {
    let compose = format!("services: {{app: {{image: {image}, command: sleep 600}}}}");
    let mut stack = Stack::parse(name, &compose, &BTreeMap::new()).unwrap();
    stack.runtime = engine.runtime();
    let before = engine.stack_containers(name).await.unwrap();
    let existing: Vec<String> = before.iter().map(|c| c.name.clone()).collect();

    for step in stack.deploy_steps(&existing) {
        if let Err(error) = engine.step(&step).await
            && !step.may_fail
        {
            panic!("{}: {error}", step.title);
        }
    }

    let after = engine.stack_containers(name).await.unwrap();
    let mut removals = Vec::new();
    for id in replaced_images(&before, &after) {
        let removal = engine.remove_image(&id).await.unwrap();
        removals.push((id, removal));
    }
    removals
}

async fn remove(engine: &Containers, name: &str) {
    let existing: Vec<String> = engine
        .stack_containers(name)
        .await
        .unwrap()
        .into_iter()
        .map(|c| c.name)
        .collect();
    for step in remove_steps(name, &existing, &[]) {
        let _ = engine.step(&step).await;
    }
}

#[tokio::test]
#[ignore]
async fn a_redeploy_removes_the_image_it_replaced_and_keeps_the_rest() {
    let engine = common::engine();
    engine_cli(&engine, &["pull", UNRELATED]).expect("pull the unrelated image");

    assert!(deploy(&engine, "rizzy-it-images", OLD).await.is_empty());
    let old = image_id(&engine, OLD).unwrap();
    let unrelated = image_id(&engine, UNRELATED).unwrap();

    let removals = deploy(&engine, "rizzy-it-images", NEW).await;
    println!("redeploy onto {NEW}: {removals:?}");
    assert_eq!(removals, [(old.clone(), ImageRemoval::Removed)]);
    assert!(!exists(&engine, &old), "the replaced image is gone");
    assert!(exists(&engine, &unrelated), "an image no deploy used stays");

    // Another stack runs the image this one is about to leave: the engine keeps it.
    let new = image_id(&engine, NEW).unwrap();
    assert!(deploy(&engine, "rizzy-it-images-other", NEW).await.is_empty());
    let removals = deploy(&engine, "rizzy-it-images", OLD).await;
    println!("redeploy back onto {OLD} while another stack runs {NEW}: {removals:?}");
    assert!(matches!(removals.as_slice(), [(id, ImageRemoval::Kept(_))] if *id == new));
    assert!(exists(&engine, &new), "an image another container runs stays");

    remove(&engine, "rizzy-it-images").await;
    remove(&engine, "rizzy-it-images-other").await;
    assert_eq!(engine.remove_image(&new).await.unwrap(), ImageRemoval::Removed);
    assert_eq!(engine.remove_image(&new).await.unwrap(), ImageRemoval::Missing);
}
