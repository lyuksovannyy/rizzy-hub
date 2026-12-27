//! Deploys the block the hub writes into a Compose file for each database it offers, until the
//! block's own health check passes, and connects with the URL an app gets. Needs Podman (or
//! Docker with `RIZZY_TEST_RUNTIME=docker`) and Docker Hub, so it only runs on request:
//! `cargo test -p hub-ops --test database_blocks_podman -- --ignored`.

use std::collections::BTreeMap;
use std::process::Command;

use hub_ops::compose::remove_steps;
use hub_ops::compose_database::add_database;
use hub_ops::labels::Update;
use hub_ops::{Containers, Engine, Stack, Step};

mod common;

struct Database {
    engine: Containers,
    stack: Stack,
    container: String,
    password: String,
    url: String,
}

impl Database {
    fn cli(&self, args: &[&str]) -> (bool, String) {
        let output = Command::new(self.engine.runtime().program())
            .args(args)
            .output()
            .unwrap();
        let text = [output.stdout, output.stderr].concat();

        (output.status.success(), String::from_utf8_lossy(&text).into_owned())
    }

    /// Another container on the database's network, as an app in the same file would be.
    fn ask_as_an_app(&self, image: &str, script: &str) -> (bool, String) {
        let network = format!("{}_default", self.stack.name);
        let inspect = self.cli(&[
            "inspect",
            "--format",
            "{{range $name, $_ := .NetworkSettings.Networks}}{{$name}}{{end}}",
            &self.container,
        ]);
        let network = if inspect.0 {
            inspect.1.trim().to_owned()
        } else {
            network
        };

        self.cli(&[
            "run",
            "--rm",
            "--network",
            &network,
            "--env",
            &format!("URL={}", self.url),
            "--entrypoint",
            "sh",
            image,
            "-c",
            script,
        ])
    }

    async fn remove(&self) {
        for step in remove_steps(
            &self.stack.name,
            std::slice::from_ref(&self.container),
            &self.stack.backed_up_volumes(),
        ) {
            let _ = self.engine.step(&Step { may_fail: true, ..step }).await;
        }
    }
}

/// The newest version is what somebody gets who doesn't choose, so `RIZZY_TEST_VERSIONS` can
/// name others: `postgres=18.1,redis=8.4.0`.
fn version(kind: Engine) -> String {
    std::env::var("RIZZY_TEST_VERSIONS")
        .unwrap_or_default()
        .split(',')
        .filter_map(|pair| pair.split_once('='))
        .find(|(key, _)| *key == kind.key())
        .map_or_else(|| kind.default_version().to_owned(), |(_, version)| version.to_owned())
}

async fn deploy(kind: Engine) -> Database {
    let engine = common::engine();
    let app = "services:\n  app:\n    image: x\n";
    let draft = add_database(app, &BTreeMap::new(), kind, &version(kind), Some("app"), Update::Off).unwrap();
    let env: BTreeMap<String, String> = draft.env.iter().cloned().collect();
    let name = format!("rizzy-probe-engines-{}", kind.key());

    let mut stack = Stack::parse(&name, &draft.compose, &env).unwrap();
    stack.runtime = engine.runtime();
    let url = stack.services.iter().find(|s| s.name == "app").unwrap().env[0]
        .1
        .clone();
    stack.services.retain(|service| service.name == draft.service);
    let database = Database {
        container: stack.container_name(&draft.service),
        password: env
            .iter()
            .find(|(key, _)| key.ends_with("_PASSWORD"))
            .unwrap()
            .1
            .clone(),
        engine,
        stack,
        url,
    };
    database.remove().await;

    // Its last step waits until the container reports healthy.
    for step in database.stack.deploy_steps(&[]) {
        if let Err(error) = database.engine.step(&step).await
            && !step.may_fail
        {
            let log = database.cli(&["logs", "--tail", "40", &database.container]).1;
            database.remove().await;
            panic!("{}: {error}\n{log}", step.title);
        }
    }

    database
}

/// Checks from inside an app's container that the URL works, then takes everything away.
async fn answers(kind: Engine, script: &str, expected: &str) {
    let database = deploy(kind).await;
    let state = database.cli(&["inspect", "--format", "{{.State.Health.Status}}", &database.container]);
    let image = kind.image(&version(kind));
    let answer = database.ask_as_an_app(&image, script);
    database.remove().await;

    assert_eq!(state.1.trim(), "healthy");
    assert!(answer.0 && answer.1.contains(expected), "{}", answer.1);
}

#[tokio::test]
#[ignore = "needs podman and network access"]
async fn postgresql_turns_healthy_and_answers_its_url() {
    answers(Engine::Postgres, r#"psql "$URL" -tAc "select 40 + 2""#, "42").await;
}

#[tokio::test]
#[ignore = "needs podman and network access"]
async fn mariadb_turns_healthy_and_answers_its_credentials() {
    // Its client takes no URL, so the script takes `mysql://user:password@host:port/name` apart.
    let script = r#"rest="${URL#*://}"; login="${rest%%@*}"; host="${rest#*@}"
MYSQL_PWD="${login#*:}" mariadb -u"${login%%:*}" -h"${host%%:*}" "${host#*/}" -e "select 40 + 2""#;

    answers(Engine::MariaDb, script, "42").await;
}

#[tokio::test]
#[ignore = "needs podman and network access"]
async fn mongodb_turns_healthy_and_answers_its_url() {
    answers(
        Engine::MongoDb,
        r#"mongosh "$URL" --quiet --eval "db.x.insertOne({ a: 1 }).acknowledged""#,
        "true",
    )
    .await;
}

/// Redis and Valkey are one program under two names as far as the hub is concerned.
async fn keeps_its_password_to_itself(kind: Engine, client: &str) {
    let database = deploy(kind).await;
    let image = kind.image(&version(kind));
    // valkey-cli takes the empty user in the URL for a name, unlike the libraries apps use, so the
    // script takes `redis://:password@host:port/0` apart.
    let app = |command: &str| {
        format!(
            r#"rest="${{URL#redis://:}}"; host="${{rest#*@}}"
REDISCLI_AUTH="${{rest%%@*}}" {client} -h "${{host%%:*}}" -n "${{host#*/}}" {command}"#
        )
    };
    let with = database.ask_as_an_app(&image, &app("set key kept"));
    let without = database.ask_as_an_app(&image, &format!("{client} -h {} get key", kind.key()));
    let listed = database.cli(&["top", &database.container]);
    let inside = database.cli(&[
        "exec",
        &database.container,
        "sh",
        "-c",
        "cat /proc/[0-9]*/cmdline | tr '\\0' ' '",
    ]);
    let restarted = database.cli(&["restart", &database.container]);
    let mut kept = (false, String::new());
    for _ in 0..20 {
        kept = database.ask_as_an_app(&image, &app("get key"));
        if kept.1.contains("kept") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }

    // An environment that lost the password must not open the server to its network.
    let open = database.cli(&[
        "run",
        "--rm",
        "--env",
        &format!("{}_PASSWORD=", kind.key().to_uppercase()),
        &image,
        "sh",
        "-c",
        &database.stack.services[0].command[2].replacen("exec ", "exec timeout 10 ", 1),
    ]);
    database.remove().await;

    assert!(with.1.contains("OK"), "{}", with.1);
    assert!(without.1.contains("NOAUTH"), "{}", without.1);
    assert!(listed.0 && inside.0, "{} {}", listed.1, inside.1);
    assert!(inside.1.contains(&format!("{}-server", kind.key())), "{}", inside.1);
    for text in [listed.1, inside.1] {
        assert!(!text.contains(&database.password), "{text}");
    }
    assert!(restarted.0, "{}", restarted.1);
    assert!(kept.1.contains("kept"), "{}", kept.1);
    assert!(open.1.contains("requirepass"), "it refused to start: {}", open.1);
    assert!(!open.1.contains("Ready to accept connections"), "{}", open.1);
}

#[tokio::test]
#[ignore = "needs podman and network access"]
async fn redis_turns_healthy_and_hides_its_password() {
    keeps_its_password_to_itself(Engine::Redis, "redis-cli").await;
}

#[tokio::test]
#[ignore = "needs podman and network access"]
async fn valkey_turns_healthy_and_hides_its_password() {
    keeps_its_password_to_itself(Engine::Valkey, "valkey-cli").await;
}
