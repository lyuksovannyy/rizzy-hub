//! Reads a file out of a real container. Needs Podman (or Docker with `RIZZY_TEST_RUNTIME=docker`),
//! so it only runs on request: `cargo test -p hub-ops --test copy_out_podman -- --ignored`.

use hub_ops::{Action, RunSpec};

mod common;

#[tokio::test]
#[ignore = "needs a container engine"]
async fn one_small_file_comes_out_of_a_container() {
    const SCRIPT: &str = "mkdir /data && printf 'icon' > /data/icon.png && ln -s /data/icon.png /link.png \
        && dd if=/dev/zero of=/data/big bs=1M count=50 && touch /ready; sleep 600";
    let engine = common::engine();
    let spec = RunSpec {
        name: "rizzy-probe-displays-copy".into(),
        image: "mirror.gcr.io/library/alpine:3".into(),
        command: ["sh", "-c", SCRIPT].map(String::from).to_vec(),
        ..RunSpec::default()
    };
    engine.run_detached(&spec).await.unwrap();
    let copy = async |path: &str| {
        engine
            .copy_out(&spec.name, path, 1024)
            .await
            .map_err(|error| error.to_string())
    };
    while copy("/ready").await.is_err() {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }

    let icon = copy("/data/icon.png").await;
    let link = copy("/link.png").await;
    let refused = [copy("/data/big").await, copy("/data").await, copy("/nothing").await];
    let relative = copy("data/icon.png").await;
    engine.act(&spec.name, Action::Stop).await.unwrap();
    let stopped = copy("/data/icon.png").await;
    engine.act(&spec.name, Action::Remove).await.unwrap();

    for found in [icon, link, stopped] {
        assert_eq!(found.unwrap(), b"icon");
    }
    let [big, folder, missing] = refused.map(Result::unwrap_err);
    assert!(big.contains("/data/big is larger than 1 KB"), "{big}");
    assert!(folder.contains("/data is not a file"), "{folder}");
    assert!(missing.contains("/nothing"), "{missing}");
    assert!(relative.is_err());
}
