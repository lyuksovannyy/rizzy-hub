//! Samples this machine with real containers on the local engine. Needs Podman (or Docker with
//! `RIZZY_TEST_RUNTIME=docker`), so it only runs on request:
//! `cargo test -p hub-ops --test sample_podman -- --ignored`.

use std::time::Duration;

use hub_ops::host::{self, ContainerSample};
use hub_ops::{Action, RunSpec};

mod common;

const IMAGE: &str = "mirror.gcr.io/library/alpine:3";

#[tokio::test]
#[ignore = "needs a container engine"]
async fn a_sample_tells_a_stopped_and_a_looping_container_from_a_running_one() {
    let engine = common::engine();
    let spec = |part: &str, script: &str| RunSpec {
        name: format!("rizzy-probe-w8-alerts-{part}"),
        image: IMAGE.into(),
        labels: vec![("rizzy.stack".into(), "w8".into())],
        command: ["sh", "-c", script].map(String::from).to_vec(),
        ..RunSpec::default()
    };
    let specs = [
        spec("up", "sleep 600"),
        spec("down", "sleep 600"),
        spec("loop", "sleep 0.2; exit 7"),
    ];
    for spec in &specs {
        engine.run_detached(spec).await.unwrap();
    }
    engine.act(&specs[1].name, Action::Stop).await.unwrap();
    tokio::time::sleep(Duration::from_secs(5)).await;

    let sample = host::sample(&engine).await;
    for spec in &specs {
        engine.act(&spec.name, Action::Remove).await.unwrap();
    }

    let sample = sample.unwrap();
    assert!(sample.cpu_percent.is_some());
    assert!((1..=100).contains(&sample.memory.unwrap().percent()));
    assert!((1..=100).contains(&sample.disk.unwrap().percent()));
    let containers = sample.containers.unwrap();
    let find = |spec: &RunSpec| -> &ContainerSample { containers.iter().find(|c| c.name == spec.name).unwrap() };
    assert!(find(&specs[0]).is_running() && find(&specs[0]).should_run());
    assert!(!find(&specs[1]).is_running() && find(&specs[1]).should_run());
    assert!(find(&specs[2]).restarts >= 2, "{:?}", find(&specs[2]));
    assert!(specs.iter().all(|spec| find(spec).stack.as_deref() == Some("w8")));
}
