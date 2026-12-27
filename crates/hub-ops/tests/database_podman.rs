//! Runs each managed database engine with the local `podman`, writes to it and dumps it. Needs
//! Podman and Docker Hub, so it only runs on request: `cargo test -p hub-ops -- --ignored`.

use std::time::Duration;

use hub_ops::database::generate_secret;
use hub_ops::{Containers, Engine, ManagedDatabase, Step};

mod common;

async fn run(podman: &Containers, steps: &[Step]) {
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
        replaces: false,
        finishes: false,
        wait: None,
        env: Vec::new(),
    }
}

async fn wait_for(podman: &Containers, container: &str, script: &str) {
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
    let podman = common::engine();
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
        runtime: podman.runtime(),
    };

    run(&podman, &database.deploy_steps().unwrap()).await;
    wait_for(&podman, &database.container, seed).await;

    let path = std::env::temp_dir().join(format!(
        "rizzy-dump-{}.{}",
        engine.key(),
        engine.dump_extension().unwrap()
    ));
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

/// A shell script about one table (or collection), by name.
type Probe = fn(&str) -> String;

/// Scripts that create a table and check it is there.
fn probes(engine: Engine) -> (Probe, Probe) {
    match engine {
        Engine::MariaDb => (
            |t| format!(r#"mariadb -uapp -p"$MARIADB_PASSWORD" app -e "create table {t} (id int)""#),
            |t| format!(r#"mariadb -uapp -p"$MARIADB_PASSWORD" app -e "select 1 from {t}""#),
        ),
        Engine::MySql => (
            |t| format!(r#"mysql -uapp -p"$MYSQL_PASSWORD" app -e "create table {t} (id int)""#),
            |t| format!(r#"mysql -uapp -p"$MYSQL_PASSWORD" app -e "select 1 from {t}""#),
        ),
        Engine::Postgres => (
            |t| {
                format!(
                    r#"PGPASSWORD="$POSTGRES_PASSWORD" psql -v ON_ERROR_STOP=1 -h 127.0.0.1 -U app -d app -c "create table {t} (id int)""#
                )
            },
            |t| {
                format!(
                    r#"PGPASSWORD="$POSTGRES_PASSWORD" psql -v ON_ERROR_STOP=1 -h 127.0.0.1 -U app -d app -c "select 1 from {t}""#
                )
            },
        ),
        Engine::MongoDb => (
            |t| {
                format!(
                    r#"mongosh --quiet -u app -p "$MONGO_INITDB_ROOT_PASSWORD" --authenticationDatabase admin app --eval "db.{t}.insertOne({{ a: 1 }})""#
                )
            },
            |t| {
                format!(
                    r#"mongosh --quiet -u app -p "$MONGO_INITDB_ROOT_PASSWORD" --authenticationDatabase admin app --eval "if (db.{t}.countDocuments() !== 1) quit(1)""#
                )
            },
        ),
        Engine::Redis | Engine::Valkey => unreachable!("they have no dump"),
    }
}

/// Dumps, writes more, then restores the dump the way the hub does: an empty volume, the engine
/// initialising it again, the dump loaded. What was written after the dump must be gone.
async fn restore_round_trip(engine: Engine) {
    let podman = common::engine();
    let (create, exists) = probes(engine);
    let database = ManagedDatabase {
        container: format!("rizzy-restore-{}", engine.key()),
        engine,
        version: engine.default_version().into(),
        network: "rizzy-test-databases".into(),
        publish: None,
        database: "app".into(),
        username: "app".into(),
        password: generate_secret(),
        root_password: generate_secret(),
        runtime: podman.runtime(),
    };
    run(&podman, &database.remove_steps(true)).await;
    run(&podman, &database.deploy_steps().unwrap()).await;
    wait_for(&podman, &database.container, &create("before_dump")).await;

    let path = std::env::temp_dir().join(format!(
        "rizzy-restore-{}.{}",
        engine.key(),
        engine.dump_extension().unwrap()
    ));
    podman.dump(&database.container, engine, &path).await.unwrap();
    podman
        .step(&shell(&database.container, &create("after_dump")))
        .await
        .unwrap();

    let mut steps = database.remove_steps(true);
    steps.extend(database.deploy_steps().unwrap());
    run(&podman, &steps).await;
    podman
        .wait_ready(&database.container, engine, Duration::from_secs(180))
        .await
        .unwrap();
    let complaints = podman
        .load(&database.container, engine.load_script().unwrap(), &path)
        .await
        .unwrap();
    eprintln!("{} load said: {complaints}", engine.label());

    let restored = podman.step(&shell(&database.container, &exists("before_dump"))).await;
    let lost = podman.step(&shell(&database.container, &exists("after_dump"))).await;
    run(&podman, &database.remove_steps(true)).await;
    let _ = std::fs::remove_file(&path);

    restored.expect("what the dump held is back");
    assert!(lost.is_err(), "what came after the dump is gone");
}

#[tokio::test]
#[ignore = "needs podman and network access"]
async fn mariadb_restores_a_dump_into_a_fresh_container() {
    restore_round_trip(Engine::MariaDb).await;
}

#[tokio::test]
#[ignore = "needs podman and network access"]
async fn mysql_restores_a_dump_into_a_fresh_container() {
    restore_round_trip(Engine::MySql).await;
}

#[tokio::test]
#[ignore = "needs podman and network access"]
async fn postgres_restores_a_dump_into_a_fresh_container() {
    restore_round_trip(Engine::Postgres).await;
}

#[tokio::test]
#[ignore = "needs podman and network access"]
async fn mongodb_restores_a_dump_into_a_fresh_container() {
    restore_round_trip(Engine::MongoDb).await;
}

/// The hub's own database: only its one database travels, so the new server's users stay.
#[tokio::test]
#[ignore = "needs podman and network access"]
async fn the_hubs_mariadb_survives_a_dump_and_a_load_into_a_new_server() {
    let podman = common::engine();
    let name = "rizzy-test-hub-mariadb";
    let start = |password: &str| Step {
        title: "start".into(),
        args: [
            "run",
            "--detach",
            "--name",
            name,
            "--env",
            "MARIADB_RANDOM_ROOT_PASSWORD=1",
            "--env",
            "MARIADB_DATABASE=rizzy",
            "--env",
            "MARIADB_USER=rizzy",
            "--env",
            &format!("MARIADB_PASSWORD={password}"),
            "docker.io/library/mariadb:11",
        ]
        .map(String::from)
        .to_vec(),
        timeout: Duration::from_secs(300),
        may_fail: false,
        replaces: false,
        finishes: false,
        wait: None,
        env: Vec::new(),
    };
    let query = |sql: &str| {
        shell(
            name,
            &format!(r#"mariadb -urizzy -p"$MARIADB_PASSWORD" rizzy -e "{sql}""#),
        )
    };

    let _ = podman.act(name, hub_ops::Action::Remove).await;
    podman.step(&start("old-password-123")).await.unwrap();
    wait_for(&podman, name, r#"mariadb -urizzy -p"$MARIADB_PASSWORD" rizzy -e "create table servers (id int); insert into servers values (7)""#).await;
    let path = std::env::temp_dir().join("rizzy-hub-db.sql");
    podman
        .dump_with(name, hub_ops::database::HUB_MARIADB_DUMP, &path)
        .await
        .unwrap();

    podman
        .step(&Step {
            title: "remove".into(),
            args: ["rm", "--force", "--volumes", name].map(String::from).to_vec(),
            timeout: Duration::from_secs(60),
            may_fail: false,
            replaces: false,
            finishes: false,
            wait: None,
            env: Vec::new(),
        })
        .await
        .unwrap();
    podman.step(&start("new-password-456")).await.unwrap();
    podman
        .wait_ready(name, Engine::MariaDb, Duration::from_secs(180))
        .await
        .unwrap();
    podman
        .load(name, hub_ops::database::HUB_MARIADB_LOAD, &path)
        .await
        .unwrap();

    let rows = podman.step(&query("select id from servers")).await;
    let _ = podman
        .step(&Step {
            title: "remove".into(),
            args: ["rm", "--force", "--volumes", name].map(String::from).to_vec(),
            timeout: Duration::from_secs(60),
            may_fail: true,
            replaces: false,
            finishes: false,
            wait: None,
            env: Vec::new(),
        })
        .await;
    let _ = std::fs::remove_file(&path);

    assert!(
        rows.unwrap().contains('7'),
        "the new server's own password still works and holds the rows"
    );
}
