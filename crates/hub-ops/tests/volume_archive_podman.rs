//! Backs a real volume up and restores it with the local `podman`. Needs Podman and Docker Hub,
//! so it only runs on request: `cargo test -p hub-ops -- --ignored`.

use std::time::Duration;

use hub_ops::{Containers, Step};

mod common;

const VOLUME: &str = "rizzy-archive-test_data";
const STACK: &str = "rizzy-archive-test";

fn step(args: &[&str]) -> Step {
    Step {
        title: args.join(" "),
        args: args.iter().map(|a| (*a).to_owned()).collect(),
        timeout: Duration::from_secs(300),
        may_fail: false,
        replaces: false,
        finishes: false,
        wait: None,
        env: Vec::new(),
    }
}

async fn in_volume(podman: &Containers, script: &str) -> String {
    let mount = format!("{VOLUME}:/data");
    podman
        .step(&step(&[
            "run",
            "--rm",
            "-v",
            &mount,
            "docker.io/library/alpine:3",
            "sh",
            "-c",
            script,
        ]))
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "needs Podman and network access"]
async fn a_volume_survives_export_and_import() {
    let podman = common::engine();
    let dir = std::env::temp_dir().join("rizzy-archive-test");
    tokio::fs::create_dir_all(&dir).await.unwrap();
    let archive = dir.join("data.tar.gz");
    let _ = podman.step(&step(&["volume", "rm", "--force", VOLUME])).await;
    podman.step(&step(&["volume", "create", VOLUME])).await.unwrap();

    in_volume(&podman, "echo before > /data/kept").await;
    let size = podman.export_volume(VOLUME, &archive).await.unwrap();
    assert!(size > 0);

    in_volume(&podman, "echo after > /data/kept && echo stray > /data/stray").await;
    podman.import_volume(VOLUME, STACK, &archive).await.unwrap();

    let listing = in_volume(&podman, "cat /data/kept; ls /data").await;
    assert!(listing.contains("before"));
    assert!(!listing.contains("stray"));

    podman.step(&step(&["volume", "rm", "--force", VOLUME])).await.unwrap();
    tokio::fs::remove_dir_all(&dir).await.unwrap();
}
