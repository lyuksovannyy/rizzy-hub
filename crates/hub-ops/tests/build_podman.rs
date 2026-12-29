//! Builds an image from a repository archive with the local `podman`, the way a deploy from
//! Git does. Needs Podman and Docker Hub: `cargo test -p hub-ops -- --ignored`.

use std::collections::BTreeMap;
use std::fs::File;
use std::path::PathBuf;

use flate2::Compression;
use flate2::write::GzEncoder;
use hub_ops::Stack;
use hub_ops::archive::overlay;
use hub_ops::compose::remove_steps;

mod common;

const COMPOSE: &str = "
services:
  web:
    build:
      context: ..
      dockerfile: app/Containerfile
      args: [GREETING]
";

const CONTAINERFILE: &str = "FROM docker.io/library/alpine:3
ARG GREETING
COPY app/hello.txt /hello.txt
RUN echo \"$GREETING\" >> /hello.txt
HEALTHCHECK --interval=2s CMD test -f /hello.txt
CMD [\"sh\", \"-c\", \"cat /hello.txt && exec sleep 600\"]
";

/// Shaped like a GitHub tarball: everything under one `owner-repo-sha/` folder.
fn repository_archive(path: &std::path::Path) {
    let mut builder = tar::Builder::new(GzEncoder::new(File::create(path).unwrap(), Compression::fast()));
    for (name, body) in [
        ("egor-blog-1a2b3c/deploy/compose.yaml", COMPOSE),
        ("egor-blog-1a2b3c/app/Containerfile", CONTAINERFILE),
        ("egor-blog-1a2b3c/app/hello.txt", "from the repo\n"),
    ] {
        let mut header = tar::Header::new_gnu();
        header.set_size(body.len() as u64);
        header.set_mode(0o644);
        builder.append_data(&mut header, name, body.as_bytes()).unwrap();
    }
    builder.into_inner().unwrap().finish().unwrap();
}

#[tokio::test]
#[ignore]
async fn a_service_is_built_from_its_repository_and_started() {
    let podman = common::engine();
    let env = BTreeMap::from([("GREETING".to_owned(), "and the build arg".to_owned())]);
    let mut stack = Stack::parse("rizzy-it-build", COMPOSE, &env).unwrap();
    stack.runtime = podman.runtime();
    let dir = std::env::temp_dir().join(format!("rizzy-it-build-{}", hub_ops::hex(4)));
    std::fs::create_dir_all(&dir).unwrap();
    let archive = dir.join("source.tar.gz");
    repository_archive(&archive);
    // The hub's own versions of two files: one the repository has, and one it doesn't.
    let overlaid = dir.join("overlaid.tar.gz");
    let own = BTreeMap::from([
        (
            PathBuf::from("app/Containerfile"),
            CONTAINERFILE
                .replace(
                    "CMD [",
                    "COPY app/extra.txt /extra.txt\nRUN cat /extra.txt >> /hello.txt\nCMD [",
                )
                .into_bytes(),
        ),
        (PathBuf::from("app/extra.txt"), b"from the hub\n".to_vec()),
    ]);
    overlay(&archive, &overlaid, &own).unwrap();

    podman.prepare_builds(&mut stack, "deploy", &overlaid).await.unwrap();
    common::deploy(&podman, &stack)
        .await
        .unwrap_or_else(|(title, error)| panic!("{title}: {error}"));

    let web = &common::standing(&podman, &stack.name).await[0];
    let check = web.check.expect("the one of its Dockerfile");
    assert_eq!(check.interval, Some(std::time::Duration::from_secs(2)));
    let mut logs = String::new();
    for _ in 0..20 {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        logs = podman.logs("rizzy-it-build-web", 10).await.unwrap();
        if !logs.is_empty() {
            break;
        }
    }
    assert!(logs.contains("from the repo"), "{logs}");
    assert!(logs.contains("and the build arg"), "{logs}");
    assert!(logs.contains("from the hub"), "{logs}");
    let volumes = hub_ops::Step {
        title: "volumes".into(),
        args: vec!["volume".into(), "ls".into(), "--quiet".into()],
        timeout: std::time::Duration::from_secs(30),
        may_fail: false,
        wait: None,
        env: Vec::new(),
    };
    assert!(!podman.step(&volumes).await.unwrap().contains("rizzy-it-build-source"));

    for step in remove_steps(&stack.name, &["rizzy-it-build-web".to_owned()], &[]) {
        let _ = podman.step(&step).await;
    }
    std::fs::remove_dir_all(dir).unwrap();
}
