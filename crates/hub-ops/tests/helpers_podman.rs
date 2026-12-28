//! Ends helper containers on the local engine. Needs an engine and Docker Hub, so it only runs on
//! request: `cargo test -p hub-ops --test helpers_podman -- --ignored`.

use std::time::Duration;

use hub_ops::{Containers, Step};

mod common;

/// Every helper here begins like this, up to the last of its sixteen digits.
const NAMED: &str = "rizzy-hub-files-7e57000000000";
const KEPT: &str = "rizzy-hub-files-7e57000000000fff";

async fn helper(engine: &Containers, name: &str, volume: &str, seconds: &str) {
    let label = format!("rizzy.helper={volume}");
    let args = [
        "run",
        "--detach",
        "--rm",
        "--name",
        name,
        "--label",
        &label,
        "docker.io/library/alpine:3",
        "sleep",
        seconds,
    ];
    engine
        .step(&Step {
            title: name.to_owned(),
            args: args.map(String::from).to_vec(),
            timeout: Duration::from_secs(300),
            may_fail: false,
            wait: None,
            env: Vec::new(),
        })
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "needs a container engine and network access"]
async fn helpers_go_while_others_come_and_go() {
    let engine = common::engine();
    helper(&engine, KEPT, "rizzy-helpers-test-other", "300").await;
    for n in 0..3 {
        helper(&engine, &format!("{NAMED}00{n}"), "rizzy-helpers-test-data", "300").await;
        // It ends by itself about when it is looked at.
        helper(&engine, &format!("{NAMED}10{n}"), "rizzy-helpers-test-data", "1").await;
    }

    let result = engine.remove_helpers(&["rizzy-helpers-test-data".into()]).await;

    let left: Vec<String> = engine
        .containers()
        .await
        .unwrap()
        .into_iter()
        .map(|container| container.name)
        .filter(|name| name.starts_with(NAMED))
        .collect();
    engine
        .remove_helpers(&["rizzy-helpers-test-other".into()])
        .await
        .unwrap();
    result.unwrap();
    assert_eq!(left, [KEPT]);
}
