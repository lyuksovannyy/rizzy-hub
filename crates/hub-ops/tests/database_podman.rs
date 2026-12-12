//! Runs each managed database engine with the local `podman`, writes to it and dumps it. Needs
//! Podman and Docker Hub, so it only runs on request: `cargo test -p hub-ops -- --ignored`.

use std::time::Duration;

use hub_ops::database::generate_secret;
use hub_ops::{Engine, ManagedDatabase, Podman, Step};

async fn run(podman: &Podman, steps: &[Step]) {
    for step in steps {
        if let Err(error) = podman.step(step).await
            && !step.may_fail
        {
            panic!("{}: {error}", step.title);
        }
    }
}

fn shell(container: &str, script: &str) -> Step {
    Step {
        title: "exec".into(),
        args: ["exec", container, "sh", "-c", script].map(String::from).to_vec(),
        timeout: Duration::from_secs(30),
        may_fail: false,
    }
}

async fn wait_for(podman: &Podman, container: &str, script: &str) {
    let mut last = String::new();
    for _ in 0..90 {
        match podman.step(&shell(container, script)).await {
            Ok(_) => return,
            Err(error) => last = error.to_string(),
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    panic!("{container} never became ready: {last}");
}

async fn round_trip(engine: Engine, seed: &str) -> Vec<u8> {
    let podman = Podman::local();
    let database = ManagedDatabase {
        container: format!("rizzy-test-{}", engine.key()),
        engine,
        version: engine.default_version().into(),
        network: "rizzy-test-databases".into(),
        publish: None,
        database: "app".into(),
        username: "app".into(),
        password: generate_secret(),
        root_password: generate_secret(),
    };

    run(&podman, &database.deploy_steps().unwrap()).await;
    wait_for(&podman, &database.container, seed).await;

    let path = std::env::temp_dir().join(format!("rizzy-dump.{}", engine.dump_extension()));
    let size = podman.dump(&database.container, engine, &path).await.unwrap();
    let dump = std::fs::read(&path).unwrap();

    run(&podman, &database.remove_steps(true)).await;
    let _ = std::fs::remove_file(&path);

    assert_eq!(size as usize, dump.len());
    dump
}

fn mentions(dump: &[u8], marker: &str) -> bool {
    String::from_utf8_lossy(dump).contains(marker)
}

#[tokio::test]
#[ignore = "needs podman and network access"]
async fn mariadb_dumps_what_was_written() {
    let dump = round_trip(
        Engine::MariaDb,
        r#"mariadb -uapp -p"$MARIADB_PASSWORD" app -e "create table if not exists rizzy_marker (id int)""#,
    )
    .await;

    assert!(mentions(&dump, "rizzy_marker"));
}

#[tokio::test]
#[ignore = "needs podman and network access"]
async fn postgres_dumps_what_was_written() {
    let dump = round_trip(
        Engine::Postgres,
        r#"PGPASSWORD="$POSTGRES_PASSWORD" psql -v ON_ERROR_STOP=1 -h 127.0.0.1 -U app -d app -c "create table if not exists rizzy_marker (id int)""#,
    )
    .await;

    assert!(mentions(&dump, "rizzy_marker"));
}

#[tokio::test]
#[ignore = "needs podman and network access"]
async fn mongodb_dumps_what_was_written() {
    let dump = round_trip(
        Engine::MongoDb,
        r#"mongosh --quiet -u app -p "$MONGO_INITDB_ROOT_PASSWORD" --authenticationDatabase admin app --eval "db.rizzy_marker.insertOne({ a: 1 })""#,
    )
    .await;

    assert_eq!(dump[..2], [0x1f, 0x8b], "a gzipped archive");
    assert!(dump.len() > 200);
}

#[tokio::test]
#[ignore = "needs podman and network access"]
async fn mysql_dumps_what_was_written() {
    let dump = round_trip(
        Engine::MySql,
        r#"mysql -uapp -p"$MYSQL_PASSWORD" app -e "create table if not exists rizzy_marker (id int)""#,
    )
    .await;

    assert!(mentions(&dump, "rizzy_marker"));
}
