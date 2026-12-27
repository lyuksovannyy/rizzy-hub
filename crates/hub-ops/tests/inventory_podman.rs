//! What the panel reads from an engine and does to one container, image or volume. Needs the
//! local engine: `cargo test -p hub-ops --test inventory_podman -- --ignored` (Docker with
//! `RIZZY_TEST_RUNTIME=docker`).

use std::process::Command;
use std::time::Duration;

use hub_ops::{Containers, ImageRemoval, terminal};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

mod common;

const NAME: &str = "rizzy-it-inventory";
const IMAGE: &str = "mirror.gcr.io/library/alpine:3";

fn cli(engine: &Containers, args: &[&str]) -> String {
    let output = Command::new(engine.runtime().program()).args(args).output().unwrap();

    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

struct Cleanup(Containers);

impl Drop for Cleanup {
    fn drop(&mut self) {
        cli(&self.0, &["rm", "--force", NAME]);
        cli(&self.0, &["volume", "rm", NAME]);
    }
}

#[tokio::test]
#[ignore]
async fn a_machine_is_read_followed_and_cleaned_one_thing_at_a_time() {
    let engine = common::engine();
    let _cleanup = Cleanup(engine.clone());
    cli(&engine, &["volume", "create", NAME]);
    cli(
        &engine,
        &[
            "run",
            "--detach",
            "--name",
            NAME,
            "--env",
            "TOKEN=hunter2",
            "--label",
            &format!("rizzy.stack={NAME}"),
            "--volume",
            &format!("{NAME}:/data"),
            IMAGE,
            "sh",
            "-c",
            "i=0; while :; do echo out $i; echo err $i >&2; i=$((i+1)); sleep 0.2; done",
        ],
    );

    let own = engine.stack_details(NAME).await.unwrap();
    assert_eq!(own.iter().map(|one| one.name.as_str()).collect::<Vec<_>>(), [NAME]);
    assert!(engine.stack_details("rizzy-it-nothing").await.unwrap().is_empty());

    let container = engine
        .details()
        .await
        .unwrap()
        .into_iter()
        .find(|container| container.name == NAME)
        .expect("the container is listed");
    assert_eq!(container.condition().0, "running");
    assert!(container.env.contains(&"TOKEN".to_owned()));
    assert!(container.uses_volume(NAME));
    assert_eq!(engine.detail(&container.id[..12]).await.unwrap().name, NAME);

    // Its image is in use, so neither the list nor the engine lets it go...
    let images = engine.images().await.unwrap();
    let image = images.iter().find(|image| image.id == container.image_id).unwrap();
    assert!(image.size > 1_000_000);
    assert!(
        image
            .kept_because(std::slice::from_ref(&container), true)
            .unwrap()
            .contains(NAME)
    );
    assert!(matches!(
        engine.remove_image(&image.id).await.unwrap(),
        ImageRemoval::Kept(_)
    ));

    // An untagged image nothing uses is listed and goes by its ID...
    let untagged = cli(&engine, &["commit", NAME]);
    let untagged = untagged.lines().last().unwrap().trim_start_matches("sha256:");
    let images = engine.images().await.unwrap();
    let image = images
        .iter()
        .find(|image| image.id == untagged)
        .expect("the untagged image is listed");
    assert!(image.tags.is_empty());
    assert_eq!(engine.remove_image(untagged).await.unwrap(), ImageRemoval::Removed);

    assert!(engine.volumes().await.unwrap().iter().any(|volume| volume.name == NAME));
    assert!(engine.volume_sizes().await.unwrap().contains_key(NAME));
    let refused = engine.remove_volume(NAME).await.unwrap_err();
    assert!(refused.to_string().contains("use"), "{refused}");

    let mut log = terminal::follow_log(&engine, NAME, 4, Some(3600)).unwrap();
    let mut lines = Vec::new();
    while lines.len() < 10 {
        let read = tokio::time::timeout(Duration::from_secs(10), log.read());
        lines.extend(read.await.unwrap().expect("the container still runs"));
    }
    println!("{lines:#?}");
    assert!(lines.iter().all(|line| line.contains("T") && !line.contains('\r')));
    assert!(lines.iter().any(|line| line.contains(" out ")) && lines.iter().any(|line| line.contains(" err ")));

    let (mut shell, session) = terminal::open_container(&engine, NAME, 24, 80).unwrap();
    shell
        .pty
        .write_all(b"echo marker-$((40+2)); sleep 4321\n")
        .await
        .unwrap();
    let mut seen = String::new();
    let mut buffer = [0u8; 4096];
    while !seen.contains("marker-42") {
        let read = tokio::time::timeout(Duration::from_secs(10), shell.pty.read(&mut buffer))
            .await
            .unwrap()
            .unwrap();
        seen.push_str(&String::from_utf8_lossy(&buffer[..read]));
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(cli(&engine, &["exec", NAME, "ps", "-o", "args"]).contains("sleep 4321"));
    shell.child.kill().await.unwrap();
    session.hang_up().await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let left = cli(&engine, &["exec", NAME, "ps", "-o", "args"]);
    assert!(!left.contains("sleep 4321"), "{left}");

    cli(&engine, &["rm", "--force", NAME]);
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(10), async { while log.read().await.is_some() {} }).await,
        Ok(())
    );
    engine.remove_volume(NAME).await.unwrap();
}
