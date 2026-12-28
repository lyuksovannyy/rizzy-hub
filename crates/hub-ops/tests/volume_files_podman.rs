//! The files of a volume and the hand-over of the helper image on real engines. Needs an engine
//! and Docker Hub, so it only runs on request:
//! `cargo test -p hub-ops --test volume_files_podman -- --ignored --test-threads=1`, and again with
//! `RIZZY_TEST_RUNTIME=docker`. The hand-over always goes from Podman to Docker, as from the hub to
//! a server; it is left out where there is no Docker.

use std::time::{Duration, Instant};

use hub_ops::archive::HELPER_IMAGE;
use hub_ops::terminal;
use hub_ops::volume_files::{Existing, Kind};
use hub_ops::{Containers, FileError, Runtime, Step, Target};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

mod common;

/// A volume of its own, gone with the test when that got through.
struct Volume {
    engine: Containers,
    name: String,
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
    async fn new(purpose: &str) -> Self {
        let engine = common::engine();
        let name = format!("rizzy-probe-volumes-{purpose}-{}", hub_ops::hex(4));
        step(&engine, &["volume", "create", &name]).await.unwrap();
        engine.ensure_helper(&engine).await.unwrap();

        Self { engine, name }
    }

    /// What a container of the volume's own would do in it.
    async fn sh(&self, script: &str) -> String {
        let mount = format!("{}:/volume", self.name);
        step(
            &self.engine,
            &[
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
            ],
        )
        .await
        .unwrap()
    }

    async fn helpers(&self) -> Vec<String> {
        let names: Vec<String> = self
            .engine
            .details()
            .await
            .unwrap()
            .into_iter()
            .filter(|container| container.uses_volume(&self.name))
            .map(|container| container.name)
            .collect();
        names
    }

    async fn gone(self) {
        assert_eq!(self.helpers().await, Vec::<String>::new());
        self.engine.remove_volume(&self.name).await.unwrap();
    }
}

async fn everything(engine: &Containers, volume: &str, path: &str) -> Vec<u8> {
    let mut download = engine.download_file(volume, path).await.unwrap();
    let mut bytes = Vec::new();
    while let Some(chunk) = download.read().await.unwrap() {
        bytes.extend(chunk);
    }
    download.end().await;
    bytes
}

#[tokio::test]
#[ignore = "needs a container engine and network access"]
async fn files_are_listed_read_written_and_deleted() {
    let volume = Volume::new("files").await;
    let (engine, name) = (&volume.engine, volume.name.as_str());
    volume
        .sh(
            "mkdir -p conf/deep && printf 'port = 1\\n' >conf/app.ini && chown 999:998 conf/app.ini conf \
             && chmod 640 conf/app.ini && ln -s conf/app.ini link && ln -s conf folder-link && ln -s nowhere broken \
             && mkfifo pipe && printf x >\"$(printf 'line\\nbreak\\n')\" && mkdir \"$(printf 'dir\\nx')\"",
        )
        .await;

    let clicked = Instant::now();
    let listing = engine.list_files(name, "").await.unwrap();
    println!("one listing took {:?}", clicked.elapsed());
    let find = |name: &str| listing.entries.iter().find(|entry| entry.name == name).unwrap();
    assert_eq!(listing.entries.len(), 7);
    assert!(!listing.truncated);
    assert_eq!((find("conf").kind, find("conf").uid.as_str()), (Kind::Folder, "999"));
    assert_eq!(find("link").target.as_deref(), Some("conf/app.ini"));
    assert_eq!(find("link").leads_to, Some(Kind::File));
    assert_eq!(find("folder-link").leads_to, Some(Kind::Folder));
    assert_eq!((find("broken").kind, find("broken").leads_to), (Kind::Link, None));
    assert_eq!(find("pipe").kind, Kind::Other);
    assert_eq!(find("line\nbreak").size, 1);
    assert_eq!(engine.list_files(name, "dir\nx").await.unwrap().entries, []);

    // Edited through a link, with owner and mode kept and nothing left beside it.
    let opened = engine.read_file(name, "link", 1024).await.unwrap();
    assert_eq!(opened.bytes, b"port = 1\n");
    let saved = engine
        .write_file(name, "link", "порт = 2\r\n'\"$(id)".as_bytes(), &opened.checksum)
        .await
        .unwrap();
    assert_eq!(
        volume
            .sh("stat -c '%u:%g %a' conf/app.ini; ls -A conf | wc -l; [ -L link ] && echo link")
            .await,
        "999:998 640\n2\nlink\n"
    );
    let again = engine.read_file(name, "conf/app.ini", 1024).await.unwrap();
    assert_eq!(
        (again.bytes, again.checksum),
        ("порт = 2\r\n'\"$(id)".as_bytes().to_vec(), saved.clone())
    );

    // Somebody else was faster.
    volume.sh("echo theirs >conf/app.ini").await;
    assert!(matches!(
        engine.write_file(name, "conf/app.ini", b"mine", &saved).await,
        Err(FileError::Changed)
    ));
    assert_eq!(volume.sh("cat conf/app.ini; ls -A conf | wc -l").await, "theirs\n2\n");
    assert!(matches!(
        engine.read_file(name, "conf/app.ini", 3).await,
        Err(FileError::TooLarge)
    ));
    assert!(matches!(
        engine.read_file(name, "conf", 3).await,
        Err(FileError::NotAFile)
    ));
    assert!(matches!(
        engine.read_file(name, "pipe", 3).await,
        Err(FileError::NotAFile)
    ));

    // New things belong to whoever has the folder.
    engine.make_folder(name, "conf/new").await.unwrap();
    engine.make_file(name, "conf/new/empty").await.unwrap();
    assert!(matches!(
        engine.make_folder(name, "conf/new").await,
        Err(FileError::Taken)
    ));
    assert!(matches!(engine.make_file(name, "broken").await, Err(FileError::Taken)));
    assert_eq!(
        volume
            .sh("stat -c '%u:%g %a %s' conf/new/empty; stat -c '%u %a' conf/new")
            .await,
        "999:998 644 0\n999 755\n"
    );

    let big: Vec<u8> = (0..3_000_017u32).map(|n| (n % 251) as u8).collect();
    let from = std::env::temp_dir().join(format!("{name}-upload"));
    std::fs::write(&from, &big).unwrap();
    engine
        .upload_file(name, "conf/big", &from, Existing::Refuse)
        .await
        .unwrap();
    assert!(matches!(
        engine.upload_file(name, "conf/big", &from, Existing::Refuse).await,
        Err(FileError::Taken)
    ));
    assert!(matches!(
        engine.upload_file(name, "conf/new", &from, Existing::Replace).await,
        Err(FileError::NotAFile)
    ));
    engine
        .upload_file(name, "conf/big", &from, Existing::Replace)
        .await
        .unwrap();
    std::fs::remove_file(&from).unwrap();
    assert!(everything(engine, name, "conf/big").await == big);

    engine.rename_file(name, "conf/big", "-bigger one").await.unwrap();
    assert!(matches!(
        engine.rename_file(name, "conf/-bigger one", "new").await,
        Err(FileError::Taken)
    ));
    assert!(matches!(
        engine.rename_file(name, "conf/big", "x").await,
        Err(FileError::Missing)
    ));
    let tar = everything(engine, name, "conf").await;
    let mut archive = tar::Archive::new(tar.as_slice());
    let paths: Vec<String> = archive
        .entries()
        .unwrap()
        .map(|entry| entry.unwrap().path().unwrap().display().to_string())
        .collect();
    assert!(paths.iter().any(|path| path.ends_with("conf/-bigger one")), "{paths:?}");
    assert!(!everything(engine, name, "").await.is_empty());

    assert!(matches!(
        engine.delete_file(name, "conf", false).await,
        Err(FileError::NotEmpty)
    ));
    engine.delete_file(name, "folder-link", true).await.unwrap();
    engine.delete_file(name, "conf/-bigger one", false).await.unwrap();
    assert_eq!(volume.sh("ls conf | wc -l").await, "3\n");
    engine.delete_file(name, "conf", true).await.unwrap();
    engine.delete_file(name, "line\nbreak", false).await.unwrap();
    assert!(matches!(
        engine.delete_file(name, "conf", true).await,
        Err(FileError::Missing)
    ));

    volume.gone().await;
}

#[tokio::test]
#[ignore = "needs a container engine and network access"]
async fn nothing_leads_out_of_the_volume() {
    let volume = Volume::new("attacks").await;
    let (engine, name) = (&volume.engine, volume.name.as_str());
    volume
        .sh("ln -s /etc etc && ln -s ../etc/passwd passwd && ln -s /volume-other other && mkdir in && ln -s /etc/hostname in/file \
             && ln -s loop loop && ln -s /volume/in inside && ln -s /etc/passwd \"$(printf 'line\nbreak')\"")
        .await;

    let listing = engine.list_files(name, "").await.unwrap();
    let mut outside: Vec<&str> = listing
        .entries
        .iter()
        .filter(|entry| entry.outside)
        .map(|entry| entry.name.as_str())
        .collect();
    outside.sort_unstable();
    assert_eq!(outside, ["etc", "line\nbreak", "other", "passwd"]);
    let inside = listing.entries.iter().find(|entry| entry.name == "inside").unwrap();
    assert_eq!(inside.leads_to, Some(Kind::Folder));

    for path in ["etc", "passwd", "in/file", "etc/passwd"] {
        assert!(
            matches!(engine.list_files(name, path).await, Err(FileError::Outside)),
            "{path}"
        );
        assert!(
            matches!(engine.read_file(name, path, 1000).await, Err(FileError::Outside)),
            "{path}"
        );
        assert!(
            matches!(engine.download_file(name, path).await, Err(FileError::Outside)),
            "{path}"
        );
        let sum = "0".repeat(64);
        assert!(
            matches!(engine.write_file(name, path, b"x", &sum).await, Err(FileError::Outside)),
            "{path}"
        );
    }
    assert!(matches!(
        engine.make_folder(name, "etc/new").await,
        Err(FileError::Outside)
    ));
    assert!(matches!(
        engine.delete_file(name, "etc/passwd", true).await,
        Err(FileError::Outside)
    ));
    assert!(matches!(
        engine.rename_file(name, "etc/passwd", "x").await,
        Err(FileError::Outside)
    ));
    assert!(matches!(
        engine.read_file(name, "loop", 1000).await,
        Err(FileError::Missing)
    ));
    for path in ["../etc", "/etc", "in/../../etc", "a\0b"] {
        assert!(
            matches!(engine.list_files(name, path).await, Err(FileError::BadPath(_))),
            "{path:?}"
        );
    }
    // The link goes, not what it leads to.
    engine.delete_file(name, "etc", true).await.unwrap();

    let mistyped = format!("{name}-mistyped");
    assert!(matches!(
        engine.list_files(&mistyped, "").await,
        Err(FileError::NoVolume)
    ));
    assert!(matches!(
        engine.make_file(&mistyped, "x").await,
        Err(FileError::NoVolume)
    ));
    // Podman's `inspect` answers to the start of a name.
    assert!(matches!(
        engine.list_files(&name[..name.len() - 1], "").await,
        Err(FileError::NoVolume)
    ));
    let there = engine.volumes().await.unwrap();
    assert!(
        !there
            .iter()
            .any(|volume| volume.name == mistyped || volume.name == name[..name.len() - 1])
    );

    volume.gone().await;
}

#[tokio::test]
#[ignore = "needs a container engine and network access"]
async fn helpers_end_with_what_they_were_for() {
    let volume = Volume::new("ends").await;
    let (engine, name) = (&volume.engine, volume.name.as_str());
    volume.sh("head -c 200000000 /dev/zero >zeros").await;

    // Given up halfway: the browser went away.
    let mut download = engine.download_file(name, "zeros").await.unwrap();
    assert_eq!(download.size(), Some(200_000_000));
    download.read().await.unwrap();
    download.end().await;
    assert_eq!(volume.helpers().await, Vec::<String>::new());

    // Ended by the hub before it copies the volume, while the browser reads on.
    let mut download = engine.download_file(name, "zeros").await.unwrap();
    let names = [name.to_owned()];
    let read = async {
        loop {
            match download.read().await {
                Ok(Some(_)) => tokio::time::sleep(Duration::from_millis(20)).await,
                Ok(None) => panic!("a cut-off download looks whole"),
                Err(error) => break error,
            }
        }
    };
    let (cut, removed) = tokio::join!(read, engine.remove_helpers(&names));
    removed.unwrap();
    assert!(matches!(cut, FileError::Ended | FileError::Engine(_)), "{cut}");
    download.end().await;

    // One whose browser stopped reading holds the engine up until its client is let go, which is
    // why the hub looks out for that itself.
    let mut download = engine.download_file(name, "zeros").await.unwrap();
    download.read().await.unwrap();
    let let_go = async {
        tokio::time::sleep(Duration::from_secs(2)).await;
        download.end().await;
    };
    let started = Instant::now();
    let (removed, ()) = tokio::join!(engine.remove_helpers(&names), let_go);
    removed.unwrap();
    println!("a stuck helper was gone after {:?}", started.elapsed());

    let (mut terminal, shell) = terminal::open_volume(engine, name, HELPER_IMAGE, 24, 80).unwrap();
    terminal.pty.write_all(b"echo in-$((40 + 2))-$(pwd)\n").await.unwrap();
    let mut said = Vec::new();
    let read = async {
        let mut chunk = [0; 1024];
        while !String::from_utf8_lossy(&said).contains("in-42-/volume") {
            let read = terminal.pty.read(&mut chunk).await.unwrap();
            said.extend_from_slice(&chunk[..read]);
        }
    };
    tokio::time::timeout(Duration::from_secs(30), read).await.unwrap();
    assert_eq!(volume.helpers().await.len(), 1);
    assert!(engine.stack_containers(name).await.unwrap().is_empty());
    // The connection is killed, not closed.
    terminal.child.kill().await.unwrap();
    shell.hang_up().await.unwrap();
    assert_eq!(volume.helpers().await, Vec::<String>::new());

    // Another service that has the volume is deployed while it is backed up.
    volume.sh("head -c 200000000 /dev/urandom >noise").await;
    let archive = std::env::temp_dir().join(format!("{name}.tar.gz"));
    let mut download = engine.download_file(name, "zeros").await.unwrap();
    let close = async {
        while volume.helpers().await.len() < 2 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        engine.close_files(&names).await.unwrap();
        volume.helpers().await
    };
    let read = async {
        while let Ok(Some(_)) = download.read().await {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let (exported, left, ()) = tokio::join!(engine.export_volume(name, &archive), close, read);
    assert!(left.len() == 1 && left[0].starts_with("rizzy-hub-work-"), "{left:?}");
    assert!(exported.unwrap() > 0);
    download.end().await;
    std::fs::remove_file(&archive).unwrap();

    // `remove_helpers` ends an open one, and its terminal with it.
    let (mut terminal, shell) = terminal::open_volume(engine, name, HELPER_IMAGE, 24, 80).unwrap();
    while volume.helpers().await.is_empty() {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    engine.remove_helpers(&[name.to_owned()]).await.unwrap();
    tokio::time::timeout(Duration::from_secs(20), terminal.child.wait())
        .await
        .unwrap()
        .unwrap();
    shell.hang_up().await.unwrap();

    volume.gone().await;
}

#[tokio::test]
#[ignore = "needs Podman, Docker and network access"]
async fn the_helper_image_is_handed_over_without_moving_the_hubs_own() {
    let hub = Containers::new(Target::Local, Runtime::Podman);
    let server = Containers::new(Target::Local, Runtime::Docker);
    if server.version().await.is_err() {
        println!("no Docker here: the hand-over was not tried");
        return;
    }
    hub.ensure_helper(&hub).await.unwrap();
    let id = async |engine: &Containers, name: &str| {
        step(
            engine,
            &["image", "inspect", "--format", "{{.Id}} {{.Architecture}}", name],
        )
        .await
        .unwrap()
    };
    let own = id(&hub, HELPER_IMAGE).await;
    let images = hub.images().await.unwrap().len();

    let mut handed = Vec::new();
    for (platform, architecture) in [("linux/arm64/v8", "arm64"), ("linux/amd64", "amd64")] {
        let name = format!("localhost/rizzy-probe-volumes-helper:{architecture}");
        server.hand_over(&hub, HELPER_IMAGE, platform, &name).await.unwrap();

        assert!(id(&server, &name).await.trim().ends_with(architecture));
        assert_eq!(id(&hub, HELPER_IMAGE).await, own, "the hub's tag moved");
        assert_eq!(hub.images().await.unwrap().len(), images, "a copy stayed on the hub");
        handed.push(name);
    }

    // The hub's own exports still run, and the server's copy of its own platform does too.
    let volume = Volume::new("handed").await;
    volume.sh("echo kept >file").await;
    let archive = std::env::temp_dir().join(format!("{}.tar.gz", volume.name));
    assert!(volume.engine.export_volume(&volume.name, &archive).await.unwrap() > 0);
    std::fs::remove_file(&archive).unwrap();
    volume.gone().await;
    let ran = step(
        &server,
        &[
            "run",
            "--rm",
            "--pull=never",
            "localhost/rizzy-probe-volumes-helper:amd64",
            "echo",
            "runs",
        ],
    );
    assert_eq!(ran.await.unwrap(), "runs\n");

    for name in handed {
        step(&server, &["rmi", &name]).await.unwrap();
    }
}
