//! The parts of a restore on real engines: unpacking beside the present files, the swap, and what a
//! full disk or a link does to it. Needs an engine and Docker Hub, so it only runs on request:
//! `cargo test -p hub-ops --test volume_restore_podman -- --ignored --test-threads=1`, and again with
//! `RIZZY_TEST_RUNTIME=docker`.

use std::path::PathBuf;
use std::time::Duration;

use hub_ops::archive::{self, HELPER_IMAGE};
use hub_ops::{Action, Containers, Standstill, Step};

mod common;

struct Volume {
    engine: Containers,
    name: String,
    dir: PathBuf,
}

async fn step(engine: &Containers, args: &[&str]) -> hub_ops::Result<String> {
    engine
        .step(&Step {
            title: args.join(" "),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            timeout: Duration::from_secs(300),
            may_fail: false,
            wait: None,
            env: Vec::new(),
        })
        .await
}

impl Volume {
    async fn new(options: &[&str]) -> Self {
        let engine = common::engine();
        let name = format!("rizzy-probe-restore-{}", hub_ops::hex(4));
        step(&engine, &[&["volume", "create"], options, &[&name]].concat())
            .await
            .unwrap();
        engine.ensure_helper(&engine).await.unwrap();
        let dir = std::env::temp_dir().join(&name);
        std::fs::create_dir_all(&dir).unwrap();

        Self { engine, name, dir }
    }

    async fn sh(&self, script: &str) -> String {
        let mount = format!("{}:/volume", self.name);
        let args = [
            "run",
            "--rm",
            "--volume",
            &mount,
            "--workdir",
            "/volume",
            HELPER_IMAGE,
            "sh",
            "-c",
            script,
        ];
        step(&self.engine, &args).await.unwrap()
    }

    async fn export(&self) -> PathBuf {
        let path = self.dir.join("data.tar.gz");
        self.engine.export_volume(&self.name, &path).await.unwrap();
        path
    }

    /// Everything there is, with its owner, mode and link target.
    async fn listing(&self) -> String {
        self.sh("find . -printf '%P %u:%g %m %y %l\\n' | sort; cat a sub/b 2>/dev/null")
            .await
    }

    async fn remove(self) {
        step(&self.engine, &["volume", "rm", &self.name]).await.unwrap();
        std::fs::remove_dir_all(&self.dir).unwrap();
    }
}

#[tokio::test]
#[ignore = "needs an engine and network access"]
async fn a_restore_replaces_everything_only_at_the_swap() {
    let volume = Volume::new(&[]).await;
    let engine = &volume.engine;
    volume
        .sh("echo before >a; mkdir -p sub/.hidden; echo b >sub/b; ln -s /etc/passwd out; ln a again; ln -s ../../.. sub/up; \
             touch -- -rf .dot; chown 999:999 a sub .; chmod 600 a; chmod 2750 .")
        .await;
    let before = volume.listing().await;
    // A restore that was cut off left something, which is no part of a backup.
    assert!(!engine.holds_leftovers(&volume.name).await.unwrap());
    volume.sh("mkdir .rizzy-restore .rizzy-old; echo x >.rizzy-old/x").await;
    assert!(engine.holds_leftovers(&volume.name).await.unwrap());
    let archive = volume.export().await;
    let contents = archive::check(&archive).unwrap();
    assert_eq!(contents.special, None);

    volume
        .sh("rm -rf .rizzy-restore a sub; echo after >a; echo stray >stray; mkdir -p out2; chown 5:5 .; chmod 700 .")
        .await;
    let changed = volume.sh("cat a stray; stat -c '%u %a' .; ls -A").await;
    assert!(!engine.make_volume(&volume.name, "rizzy-probe").await.unwrap());
    assert!(engine.room_beside(&volume.name).await.unwrap() > contents.bytes);
    engine.stage_volume(&volume.name, &archive).await.unwrap();
    assert_eq!(
        volume
            .sh("cat a stray; stat -c '%u %a' .; ls -A | grep -v rizzy-restore")
            .await,
        changed,
        "the present files stay until the swap"
    );

    engine.unstage(&volume.name).await.unwrap();
    assert_eq!(volume.sh("cat a stray; stat -c '%u %a' .; ls -A").await, changed);

    engine.stage_volume(&volume.name, &archive).await.unwrap();
    engine.swap_staged(&volume.name).await.unwrap();
    assert_eq!(volume.listing().await, before);
    assert_eq!(
        volume
            .sh("stat -c %h a; test /etc/passwd -ef out && echo ours")
            .await
            .trim(),
        "2\nours"
    );
    assert!(
        engine.swap_staged(&volume.name).await.is_err(),
        "there is nothing staged"
    );
    assert_eq!(volume.listing().await, before);

    volume.remove().await;
}

#[tokio::test]
#[ignore = "needs an engine and network access"]
async fn a_file_behind_a_link_in_the_archive_stays_out_of_reach() {
    let volume = Volume::new(&[]).await;
    let engine = &volume.engine;
    volume.sh("mkdir -p outside; echo kept >outside/file").await;
    let path = volume.dir.join("evil.tar.gz");
    let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
        std::fs::File::create(&path).unwrap(),
        flate2::Compression::fast(),
    ));
    let mut link = tar::Header::new_gnu();
    link.set_entry_type(tar::EntryType::Symlink);
    link.set_size(0);
    link.set_mode(0o777);
    builder.append_link(&mut link, "way", "/volume/outside").unwrap();
    let mut file = tar::Header::new_gnu();
    file.set_size(5);
    file.set_mode(0o644);
    builder.append_data(&mut file, "way/file", &b"evil\n"[..]).unwrap();
    builder.into_inner().unwrap().finish().unwrap();

    let _ = engine.stage_volume(&volume.name, &path).await;
    assert_eq!(volume.sh("cat outside/file").await.trim(), "kept");

    volume.remove().await;
}

#[tokio::test]
#[ignore = "needs an engine and network access"]
async fn a_full_disk_leaves_the_present_files() {
    let volume = Volume::new(&["--opt", "type=tmpfs", "--opt", "device=tmpfs", "--opt", "o=size=8m"]).await;
    let engine = &volume.engine;
    // Such a volume is only there while a container has it.
    let mount = format!("{}:/volume", volume.name);
    let holder = format!("{}-holder", volume.name);
    let args = [
        "run",
        "--detach",
        "--name",
        &holder,
        "--volume",
        &mount,
        HELPER_IMAGE,
        "sleep",
        "300",
    ];
    step(engine, &args).await.unwrap();
    volume.sh("head -c 5000000 /dev/urandom >a; echo kept >b").await;
    let archive = volume.export().await;

    let room = engine.room_beside(&volume.name).await.unwrap();
    assert!(room < archive::check(&archive).unwrap().bytes, "{room}");
    let error = engine
        .stage_volume(&volume.name, &archive)
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("No space left") || error.contains("Wrote only"),
        "{error}"
    );
    assert!(error.lines().count() <= 3, "{error}");
    engine.unstage(&volume.name).await.unwrap();
    assert_eq!(
        volume.sh("cat b; stat -c %s a; ls -A").await.trim(),
        "kept\n5000000\na\nb"
    );

    step(engine, &["rm", "--force", &holder]).await.unwrap();
    volume.remove().await;
}

/// Both engines start one that can't stay up again and again, and only Docker has a word for the
/// moments between.
#[tokio::test]
#[ignore]
async fn a_stack_whose_containers_keep_crashing_comes_to_rest() {
    let engine = common::engine();
    let stack = format!("rizzy-probe-rest-{}", hub_ops::hex(4));
    engine.ensure_helper(&engine).await.unwrap();
    for (name, script) in [("fast", "exit 1"), ("slow", "sleep 0.4; exit 0"), ("good", "sleep 600")] {
        let (name, label) = (format!("{stack}-{name}"), format!("rizzy.stack={stack}"));
        let args = [
            "run",
            "--detach",
            "--restart",
            "always",
            "--name",
            &name,
            "--label",
            &label,
        ];
        step(&engine, &[&args[..], &[HELPER_IMAGE, "sh", "-c", script]].concat())
            .await
            .unwrap();
    }
    tokio::time::sleep(Duration::from_secs(3)).await;

    let mut standstill = Standstill::of(&engine, &stack);
    let mut stops = 0;
    loop {
        let moving = standstill.moving().await.unwrap();
        if moving.is_empty() {
            break;
        }
        for container in moving {
            engine.act(&container, Action::Stop).await.unwrap();
            stops += 1;
        }
    }
    println!("{stops} stops");
    let starts = async || {
        let found = engine.stack_containers(&stack).await.unwrap();
        assert!(found.iter().all(|container| !container.is_up()), "{found:?}");
        found.iter().map(|container| container.restarts).collect::<Vec<_>>()
    };
    let before = starts().await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    let after = starts().await;
    let all = standstill.all.len();
    for name in standstill.all {
        engine.act(&name, Action::Remove).await.unwrap();
    }

    assert_eq!((all, after), (3, before));
}
