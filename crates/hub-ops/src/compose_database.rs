//! Adds a database to a Compose file as text, so the user's comments, order and layout stay
//! as they wrote them. The result is checked by parsing it again before anyone sees it.

use std::collections::{BTreeMap, BTreeSet};

use crate::database::is_valid_version;
use crate::labels::{ICON_LABEL, NAME_LABEL, UPDATE_LABEL, Update, displays_in};
use crate::{Engine, Stack, compose};

/// Why the file can't be edited safely, in words for the user.
pub type Refusal = String;

/// The Compose file with the database added, and the variables it reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatabaseDraft {
    pub compose: String,
    /// Values for the `.env`. One that is set there already is never replaced, so an existing
    /// database keeps the password its volume was created with. One that is there but empty is:
    /// no engine starts with an empty password.
    pub env: Vec<(String, String)>,
    /// The Compose service that runs the database.
    pub service: String,
    /// The variable the app reads to connect, when it was wired into one.
    pub url_variable: Option<String>,
}

/// Adds an `engine` service pinned to `version`, its volume and generated credentials, and gives
/// `app` (a Compose service in the file) a connection URL variable. An empty file starts with it.
pub fn add_database(
    compose: &str,
    env: &BTreeMap<String, String>,
    engine: Engine,
    version: &str,
    app: Option<&str>,
    update: Update,
) -> Result<DatabaseDraft, Refusal> {
    if !Engine::OFFERED.contains(&engine) {
        return Err(refuse(&format!("The hub no longer adds {}.", engine.label())));
    }
    if !is_valid_version(version) {
        return Err(refuse(&format!("`{version}` is not a version of {}.", engine.label())));
    }

    let mut lines: Vec<&str> = compose.lines().collect();
    if !lines.iter().any(|line| is_content(line)) {
        lines.push("services:");
    }
    let services_at = top_level(&lines, "services")
        .ok_or_else(|| refuse("The file has no top-level `services:` to add the database to."))?;
    let unit = indent_unit(&lines, services_at);
    let taken: BTreeSet<String> = child_keys(&lines, services_at, unit);
    if let Some(app) = app
        && !taken.contains(app)
    {
        return Err(refuse(&format!("There is no `{app}` service in the file.")));
    }

    let base = match engine {
        Engine::Redis | Engine::Valkey => engine.key(),
        _ => "db",
    };
    let volumes = top_level(&lines, "volumes").map_or_else(BTreeSet::new, |at| {
        child_keys(&lines, at, indent_of_children(&lines, at).unwrap_or(unit))
    });
    // A volume of that name may hold somebody else's data, or an earlier database's.
    let service = (1..)
        .map(|n| numbered(base, "", n))
        .find(|name| !taken.contains(name) && !volumes.contains(&format!("{name}-data")))
        .expect("some name is free");
    let prefix = service.to_uppercase();
    let var = |name: &str| format!("{prefix}_{name}");
    let volume = format!("{service}-data");

    let mut new_env = Vec::new();
    let mut want = |key: String, value: String| {
        if env.get(&key).is_none_or(String::is_empty) {
            new_env.push((key, value));
        }
    };
    if !matches!(engine, Engine::Redis | Engine::Valkey) {
        want(var("NAME"), "app".to_owned());
        want(var("USER"), "app".to_owned());
    }
    want(var("PASSWORD"), crate::hex(16));
    if engine == Engine::MariaDb {
        want(var("ROOT_PASSWORD"), crate::hex(16));
    }
    if matches!(engine, Engine::Redis | Engine::Valkey)
        && env.get(&var("PASSWORD")).is_some_and(|password| !is_one_word(password))
    {
        return Err(refuse(&format!(
            "{} can't read the password in {}: it has a space or a quote in it. Change it, or empty it to get a new one.",
            engine.label(),
            var("PASSWORD")
        )));
    }

    let pad = |depth: usize| " ".repeat(unit * depth);
    let mut block = vec![
        format!("{}{service}:", pad(1)),
        format!("{}image: {}", pad(2), engine.image(version)),
        format!("{}restart: unless-stopped", pad(2)),
    ];
    if let Some(script) = server_script(engine) {
        block.push(format!("{}command:", pad(2)));
        block.extend(["- sh", "- -c", "- |"].map(|item| format!("{}{item}", pad(3))));
        block.extend(script.lines().map(|line| format!("{}  {line}", pad(3))));
    }
    block.push(format!("{}environment:", pad(2)));
    block.extend(
        engine_env(engine, &var)
            .into_iter()
            .map(|(key, value)| format!("{}{key}: \"{value}\"", pad(3))),
    );
    block.push(format!("{}volumes:", pad(2)));
    block.push(format!("{}- {volume}:{}", pad(3), engine.data_dir(version)));
    block.push(format!("{}labels:", pad(2)));
    block.push(format!(
        "{}{NAME_LABEL}: \"{}\"",
        pad(3),
        display_name(compose, env, engine)
    ));
    block.push(format!("{}{ICON_LABEL}: \"brand:{}\"", pad(3), engine.brand()));
    if let Some(value) = update.label() {
        block.push(format!("{}{UPDATE_LABEL}: \"{value}\"", pad(3)));
    }
    block.push(format!("{}healthcheck:", pad(2)));
    block.extend(
        [
            format!("test: {}", health_test(engine)),
            "interval: 10s".into(),
            "timeout: 5s".into(),
            "retries: 5".into(),
            "start_period: 30s".into(),
        ]
        .map(|line| format!("{}{line}", pad(3))),
    );

    let mut out: Vec<String> = lines.iter().map(|line| (*line).to_owned()).collect();
    let mut url_variable = None;

    if let Some(app) = app {
        let shared = match engine {
            Engine::Redis | Engine::Valkey => None,
            _ => Some("DATABASE_URL".to_owned()),
        };
        let name = shared
            .into_iter()
            .chain((1..).map(|n| numbered(&var("URL"), "_", n)))
            .find(|candidate| !mentions(&lines, candidate))
            .expect("some name is free");
        wire(&mut out, services_at, unit, app, &name, &url(engine, &service, &var))?;
        url_variable = Some(name);
    }

    let services_at = top_level_owned(&out, "services").expect("still there");
    let end = block_end(&out, services_at);
    out.splice(end..end, block);

    match top_level_owned(&out, "volumes") {
        Some(at) if out[at].trim_end() == "volumes:" => {
            let end = block_end(&out, at);
            let beside = indent_of_children(&out, at).unwrap_or(unit);
            out.insert(end, format!("{}{volume}:", " ".repeat(beside)));
        }
        Some(_) => {
            return Err(refuse(
                "Top-level `volumes:` is written inline. Add the database by hand.",
            ));
        }
        None => {
            while out.last().is_some_and(|line| line.trim().is_empty()) {
                out.pop();
            }
            out.push("volumes:".to_owned());
            out.push(format!("{}{volume}:", pad(1)));
        }
    }

    let line_end = if compose.contains("\r\n") { "\r\n" } else { "\n" };
    let compose = out.join(line_end) + line_end;
    let mut check = env.clone();
    check.extend(new_env.iter().cloned());
    let parsed = Stack::parse("check", &compose, &check).map_err(|e| format!("The result didn't parse: {e}"))?;
    if !parsed.services.iter().any(|s| s.name == service) {
        return Err(refuse("The database didn't land in the file. Add it by hand."));
    }

    Ok(DatabaseDraft {
        compose,
        env: new_env,
        service,
        url_variable,
    })
}

/// `db`, `db2`, `db3`…
fn numbered(base: &str, between: &str, n: usize) -> String {
    if n == 1 {
        base.to_owned()
    } else {
        format!("{base}{between}{n}")
    }
}

/// "PostgreSQL", and "PostgreSQL 2" for the second one in the file.
fn display_name(compose: &str, env: &BTreeMap<String, String>, engine: Engine) -> String {
    let present = compose::images(compose, env)
        .iter()
        .filter(|image| Engine::detect(image) == Some(engine))
        .count();
    let taken: BTreeSet<String> = displays_in(compose, env)
        .into_values()
        .filter_map(|display| display.name)
        .collect();

    (present + 1..)
        .map(|n| numbered(engine.label(), " ", n))
        .find(|name| !taken.contains(name))
        .expect("some name is free")
}

/// How the app reaches the database: the variables stay in the file, their values in the environment.
fn url(engine: Engine, service: &str, var: &impl Fn(&str) -> String) -> String {
    let (scheme, port, password) = (engine.scheme(), engine.port(), var("PASSWORD"));
    if matches!(engine, Engine::Redis | Engine::Valkey) {
        return format!("{scheme}://:${{{password}}}@{service}:{port}/0");
    }

    format!(
        "{scheme}://${{{user}}}:${{{password}}}@{service}:{port}/${{{name}}}{query}",
        user = var("USER"),
        name = var("NAME"),
        query = if engine == Engine::MongoDb {
            "?authSource=admin"
        } else {
            ""
        },
    )
}

/// Redis and Valkey take their password as a setting, which would show in the process list as an
/// argument, so the server reads its settings from stdin.
fn server_script(engine: Engine) -> Option<String> {
    let (server, password) = match engine {
        Engine::Redis => ("redis-server", "REDIS_PASSWORD"),
        Engine::Valkey => ("valkey-server", "VALKEY_PASSWORD"),
        _ => return None,
    };

    // An empty password makes the setting invalid, so the server refuses to start open...
    Some(format!(
        "exec docker-entrypoint.sh {server} - <<EOF\nappendonly yes\nrequirepass $${password}\nEOF"
    ))
}

/// Healthy only once the real server answers: the images run a temporary one while they set up
/// the data, which would otherwise pass for it. PostgreSQL's listens on its socket alone and
/// MongoDB's isn't the container's first process; MariaDB's own script knows the difference.
fn health_test(engine: Engine) -> &'static str {
    match engine {
        Engine::Postgres => {
            r#"["CMD-SHELL", "pg_isready -q -h 127.0.0.1 -U \"$$POSTGRES_USER\" -d \"$$POSTGRES_DB\""]"#
        }
        Engine::MariaDb | Engine::MySql => r#"["CMD", "healthcheck.sh", "--connect", "--innodb_initialized"]"#,
        Engine::MongoDb => {
            r#"["CMD-SHELL", "[ \"$$(cat /proc/1/comm)\" = mongod ] && mongosh --quiet --eval 'db.adminCommand({ ping: 1 })'"]"#
        }
        Engine::Redis => r#"["CMD-SHELL", "REDISCLI_AUTH=\"$$REDIS_PASSWORD\" redis-cli ping | grep -q PONG"]"#,
        Engine::Valkey => r#"["CMD-SHELL", "REDISCLI_AUTH=\"$$VALKEY_PASSWORD\" valkey-cli ping | grep -q PONG"]"#,
    }
}

/// Whether a line of Redis' settings takes the value as it is, without quotes around it.
fn is_one_word(value: &str) -> bool {
    !value.contains(|c: char| c.is_whitespace() || c.is_control() || matches!(c, '"' | '\''))
}

fn engine_env(engine: Engine, var: &impl Fn(&str) -> String) -> Vec<(&'static str, String)> {
    let r = |name: &str| format!("${{{}}}", var(name));
    match engine {
        Engine::Postgres => vec![
            ("POSTGRES_DB", r("NAME")),
            ("POSTGRES_USER", r("USER")),
            ("POSTGRES_PASSWORD", r("PASSWORD")),
        ],
        Engine::MariaDb => vec![
            ("MARIADB_DATABASE", r("NAME")),
            ("MARIADB_USER", r("USER")),
            ("MARIADB_PASSWORD", r("PASSWORD")),
            ("MARIADB_ROOT_PASSWORD", r("ROOT_PASSWORD")),
        ],
        Engine::MySql => vec![
            ("MYSQL_DATABASE", r("NAME")),
            ("MYSQL_USER", r("USER")),
            ("MYSQL_PASSWORD", r("PASSWORD")),
            ("MYSQL_ROOT_PASSWORD", r("ROOT_PASSWORD")),
        ],
        Engine::MongoDb => vec![
            ("MONGO_INITDB_DATABASE", r("NAME")),
            ("MONGO_INITDB_ROOT_USERNAME", r("USER")),
            ("MONGO_INITDB_ROOT_PASSWORD", r("PASSWORD")),
        ],
        Engine::Redis => vec![("REDIS_PASSWORD", r("PASSWORD"))],
        Engine::Valkey => vec![("VALKEY_PASSWORD", r("PASSWORD"))],
    }
}

/// Puts `name: "url"` into the app service's `environment`, in the form it already uses.
fn wire(
    out: &mut Vec<String>,
    services_at: usize,
    unit: usize,
    app: &str,
    name: &str,
    url: &str,
) -> Result<(), Refusal> {
    let app_at = (services_at + 1..block_end(out, services_at))
        .find(|&i| indent(&out[i]) == unit && out[i].trim() == format!("{app}:"))
        .ok_or_else(|| refuse(&format!("`{app}` isn't written as a plain block. Wire it by hand.")))?;
    let app_end = block_end(out, app_at);
    let key_pad = indent_of_children(out, app_at).unwrap_or(unit * 2);

    let env_at =
        (app_at + 1..app_end).find(|&i| indent(&out[i]) == key_pad && out[i].trim_start().starts_with("environment:"));
    match env_at {
        Some(at) if out[at].trim() == "environment:" => {
            let end = block_end(out, at);
            let first_child = (at + 1..end).find(|&i| !out[i].trim().is_empty());
            let child_pad = first_child.map_or(key_pad + unit, |i| indent(&out[i]));
            let list = first_child.is_some_and(|i| out[i].trim_start().starts_with("- "));
            let line = if list {
                format!("{}- \"{name}={url}\"", " ".repeat(child_pad))
            } else {
                format!("{}{name}: \"{url}\"", " ".repeat(child_pad))
            };
            out.insert(end, line);
        }
        Some(_) => {
            return Err(refuse(&format!(
                "`{app}`'s environment is written inline. Wire it by hand."
            )));
        }
        None => {
            out.insert(app_at + 1, format!("{}environment:", " ".repeat(key_pad)));
            out.insert(app_at + 2, format!("{}{name}: \"{url}\"", " ".repeat(key_pad + unit)));
        }
    }

    Ok(())
}

fn refuse(message: &str) -> Refusal {
    message.to_owned()
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

fn is_content(line: &str) -> bool {
    let trimmed = line.trim();
    !trimmed.is_empty() && !trimmed.starts_with('#')
}

fn top_level(lines: &[&str], key: &str) -> Option<usize> {
    lines
        .iter()
        .position(|line| indent(line) == 0 && line.split(':').next() == Some(key) && line.contains(':'))
}

fn top_level_owned(lines: &[String], key: &str) -> Option<usize> {
    let borrowed: Vec<&str> = lines.iter().map(String::as_str).collect();
    top_level(&borrowed, key)
}

/// The index after a block's last content line, so inserts land before trailing blank lines.
fn block_end<S: AsRef<str>>(lines: &[S], at: usize) -> usize {
    let own = indent(lines[at].as_ref());
    let mut end = at + 1;
    for (i, line) in lines.iter().enumerate().skip(at + 1) {
        let line = line.as_ref();
        // Further in, a comment belongs to the block, and may be a line of a script...
        if !line.trim().is_empty() && indent(line) > own {
            end = i + 1;
        } else if is_content(line) {
            break;
        }
    }
    end
}

fn indent_of_children<S: AsRef<str>>(lines: &[S], at: usize) -> Option<usize> {
    lines[at + 1..block_end(lines, at)]
        .iter()
        .map(AsRef::as_ref)
        .find(|line| is_content(line))
        .map(indent)
}

/// How far the file indents one level, read from the first service under `services:`.
fn indent_unit(lines: &[&str], services_at: usize) -> usize {
    lines[services_at + 1..]
        .iter()
        .find(|line| is_content(line))
        .map(|line| indent(line))
        .filter(|&n| n > 0)
        .unwrap_or(2)
}

fn child_keys(lines: &[&str], at: usize, unit: usize) -> BTreeSet<String> {
    lines[at + 1..block_end(lines, at)]
        .iter()
        .filter(|line| is_content(line) && indent(line) == unit)
        .filter_map(|line| {
            line.split_once(':')
                .map(|(key, _)| key.trim().trim_matches(['"', '\'']).to_owned())
        })
        .collect()
}

fn mentions(lines: &[&str], name: &str) -> bool {
    lines.iter().any(|line| line.contains(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add(
        compose: &str,
        env: &BTreeMap<String, String>,
        engine: Engine,
        app: Option<&str>,
    ) -> Result<DatabaseDraft, Refusal> {
        add_database(compose, env, engine, engine.default_version(), app, Update::Off)
    }

    const APP: &str = "services:
    web:
        image: docker.io/library/nextcloud:30
        ports:
            - '8080:80'
        environment:
            TZ: Europe/Riga

# kept as written
volumes:
    html:
";

    #[test]
    fn a_database_lands_with_its_volume_and_the_app_gets_a_url() {
        let draft = add(APP, &BTreeMap::new(), Engine::Postgres, Some("web")).unwrap();

        assert_eq!(draft.service, "db");
        assert_eq!(draft.url_variable.as_deref(), Some("DATABASE_URL"));
        assert!(draft.compose.contains("# kept as written"));
        assert!(
            draft
                .compose
                .contains("    db:\n        image: docker.io/library/postgres:18.7\n")
        );
        assert!(draft.compose.contains(
            "            TZ: Europe/Riga\n            DATABASE_URL: \"postgres://${DB_USER}:${DB_PASSWORD}@db:5432/${DB_NAME}\"\n"
        ));
        assert!(draft.compose.contains("volumes:\n    html:\n    db-data:\n"));
        let keys: Vec<&str> = draft.env.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["DB_NAME", "DB_USER", "DB_PASSWORD"]);
        assert_eq!(draft.env[2].1.len(), 32);
    }

    #[test]
    fn a_second_database_gets_its_own_names_and_existing_passwords_stay() {
        let first = add(APP, &BTreeMap::new(), Engine::MariaDb, Some("web")).unwrap();
        let env: BTreeMap<String, String> = first.env.into_iter().collect();
        let second = add(&first.compose, &env, Engine::MongoDb, Some("web")).unwrap();

        assert_eq!(second.service, "db2");
        assert_eq!(second.url_variable.as_deref(), Some("DB2_URL"));
        assert!(second.env.iter().all(|(key, _)| key.starts_with("DB2_")));
        assert!(second.compose.contains("db2-data:/data/db"));
    }

    #[test]
    fn list_environments_and_missing_ones_are_both_handled() {
        let list = "services:\n  app:\n    image: x\n    environment:\n      - A=1\n";
        let draft = add(list, &BTreeMap::new(), Engine::MariaDb, Some("app")).unwrap();
        assert!(draft.compose.contains("      - A=1\n      - \"DATABASE_URL=mysql://"));

        let none = "services:\n  app:\n    image: x\n";
        let draft = add(none, &BTreeMap::new(), Engine::Postgres, Some("app")).unwrap();
        assert!(
            draft
                .compose
                .contains("  app:\n    environment:\n      DATABASE_URL: \"postgres://")
        );
        assert!(draft.compose.ends_with("volumes:\n  db-data:\n"));
    }

    #[test]
    fn a_script_at_the_end_keeps_its_last_line() {
        let text = "services:\n  app:\n    image: x\n    command: |\n      run\n      # done\n\n# mine\n";
        let draft = add(text, &BTreeMap::new(), Engine::Postgres, None).unwrap();

        assert!(draft.compose.contains("      run\n      # done\n  db:\n"));
        assert!(draft.compose.contains("\n# mine\n"));
    }

    #[test]
    fn it_refuses_what_it_cannot_edit_safely() {
        assert!(add("version: 3\n", &BTreeMap::new(), Engine::Postgres, None).is_err());
        assert!(add(APP, &BTreeMap::new(), Engine::Postgres, Some("nope")).is_err());
        let inline = "services:\n  app:\n    image: x\n    environment: {A: 1}\n";
        assert!(add(inline, &BTreeMap::new(), Engine::Postgres, Some("app")).is_err());
    }

    #[test]
    fn every_block_is_pinned_named_and_checked() {
        let expected = [
            (
                Engine::Postgres,
                "18.1",
                "db",
                "/var/lib/postgresql",
                "brand:postgresql",
            ),
            (Engine::MariaDb, "11.8.5", "db", "/var/lib/mysql", "brand:mariadb"),
            (Engine::MongoDb, "8.2.3", "db", "/data/db", "brand:mongodb"),
            (Engine::Redis, "8.4.0", "redis", "/data", "brand:redis"),
            (Engine::Valkey, "9.0.1", "valkey", "/data", "brand:valkey"),
        ];
        assert_eq!(expected.map(|(engine, ..)| engine), Engine::OFFERED);

        for (engine, version, service, target, icon) in expected {
            let draft = add_database(APP, &BTreeMap::new(), engine, version, Some("web"), Update::Patch).unwrap();
            let env: BTreeMap<String, String> = draft.env.iter().cloned().collect();
            let stack = Stack::parse("wiki", &draft.compose, &env).unwrap();
            assert_eq!(stack.warnings, Vec::<String>::new(), "{engine:?}");
            let block = stack.services.iter().find(|s| s.name == service).unwrap();

            assert_eq!(block.image, engine.image(version));
            assert_eq!(Engine::detect(&block.image), Some(engine));
            assert!(matches!(block.health, Some(crate::Health::Check(_))), "{engine:?}");
            assert!(
                draft.compose.contains(&format!("- {service}-data:{target}\n")),
                "{engine:?}"
            );
            let display = &displays_in(&draft.compose, &env)[service];
            assert_eq!(display.name.as_deref(), Some(engine.label()));
            assert_eq!(display.icon.as_deref(), Some(icon));
            assert!(draft.compose.contains("rizzy.update: \"patch\""));
        }
    }

    #[test]
    fn redis_gets_its_password_apart_from_its_arguments() {
        let first = add(APP, &BTreeMap::new(), Engine::Redis, Some("web")).unwrap();
        assert_eq!(first.url_variable.as_deref(), Some("REDIS_URL"));
        assert_eq!(first.env.len(), 1);
        assert_eq!(first.env[0].0, "REDIS_PASSWORD");
        assert!(
            first
                .compose
                .contains("REDIS_URL: \"redis://:${REDIS_PASSWORD}@redis:6379/0\"\n")
        );
        assert!(!first.compose.contains(UPDATE_LABEL));

        let env: BTreeMap<String, String> = first.env.into_iter().collect();
        let second = add(&first.compose, &env, Engine::Redis, Some("web")).unwrap();
        assert_eq!(second.service, "redis2");
        assert_eq!(second.url_variable.as_deref(), Some("REDIS2_URL"));
        assert!(second.compose.contains("rizzy.name: \"Redis 2\""));
        // Inside its container the variable keeps its one name.
        assert!(second.compose.contains("REDIS_PASSWORD: \"${REDIS2_PASSWORD}\""));

        let all: BTreeMap<String, String> = env.into_iter().chain(second.env).collect();
        let stack = Stack::parse("wiki", &second.compose, &all).unwrap();
        let redis = stack.services.iter().find(|s| s.name == "redis2").unwrap();
        assert_eq!(
            redis.command,
            [
                "sh",
                "-c",
                "exec docker-entrypoint.sh redis-server - <<EOF\nappendonly yes\nrequirepass $REDIS_PASSWORD\nEOF\n"
            ]
        );
    }

    #[test]
    fn a_volume_that_is_there_already_is_left_alone() {
        for declared in ["redis-data:", "redis-data: {}", "\"redis-data\": # the cache's"] {
            let text = format!(
                "services:\n  cache:\n    image: redis:7\n    volumes: ['redis-data:/data']\nvolumes:\n    {declared}\n"
            );
            let draft = add(&text, &BTreeMap::new(), Engine::Redis, None).unwrap();

            assert_eq!(draft.service, "redis2", "{declared}");
            assert_eq!(draft.env[0].0, "REDIS2_PASSWORD");
            assert!(draft.compose.contains("- redis2-data:/data\n"));
            assert!(draft.compose.ends_with(&format!("    {declared}\n    redis2-data:\n")));
        }

        // Its block is gone, its data isn't.
        let removed = "services:\n  web:\n    image: x\nvolumes:\n  db-data:\n";
        let draft = add(removed, &BTreeMap::new(), Engine::Postgres, None).unwrap();
        assert_eq!(draft.service, "db2");
    }

    #[test]
    fn an_empty_password_is_filled_in_and_one_redis_cannot_read_is_refused() {
        let env = |password: &str| BTreeMap::from([("REDIS_PASSWORD".to_owned(), password.to_owned())]);

        let draft = add(APP, &env(""), Engine::Redis, None).unwrap();
        assert_eq!(draft.env[0].0, "REDIS_PASSWORD");
        assert_eq!(draft.env[0].1.len(), 32);

        assert!(add(APP, &env("a#b\\c$d"), Engine::Redis, None).unwrap().env.is_empty());
        for password in ["a b", "pa\"ss", "it's"] {
            let refused = add(APP, &env(password), Engine::Redis, None).unwrap_err();
            assert!(refused.contains("REDIS_PASSWORD"), "{refused}");
            assert!(!refused.contains(password));
        }
    }

    #[test]
    fn a_second_one_of_a_kind_is_told_apart() {
        let by_hand = "services:\n  main:\n    image: postgres:16\n";
        let draft = add(by_hand, &BTreeMap::new(), Engine::Postgres, None).unwrap();
        assert!(draft.compose.contains("rizzy.name: \"PostgreSQL 2\""));

        let draft = add(by_hand, &BTreeMap::new(), Engine::MariaDb, None).unwrap();
        assert!(draft.compose.contains("rizzy.name: \"MariaDB\""));
    }

    #[test]
    fn an_empty_file_starts_with_the_database() {
        for blank in ["", "\n", "# my app\n"] {
            let draft = add(blank, &BTreeMap::new(), Engine::Valkey, None).unwrap();
            assert!(draft.compose.contains("services:\n  valkey:\n"), "{}", draft.compose);
            assert!(draft.compose.ends_with("volumes:\n  valkey-data:\n"));
        }
    }

    #[test]
    fn taken_variables_and_windows_line_ends_are_respected() {
        let text =
            "services:\r\n  web:\r\n    image: x\r\n    environment:\r\n      DATABASE_URL: a\r\n      DB_URL: b\r\n";
        let draft = add(text, &BTreeMap::new(), Engine::Postgres, Some("web")).unwrap();

        assert_eq!(draft.url_variable.as_deref(), Some("DB_URL_2"));
        assert_eq!(
            draft.compose.matches('\n').count(),
            draft.compose.matches("\r\n").count()
        );
    }

    #[test]
    fn mysql_and_odd_versions_are_refused() {
        assert!(add(APP, &BTreeMap::new(), Engine::MySql, None).is_err());
        for version in ["", "18 --privileged", "18\n    privileged: true"] {
            assert!(add_database(APP, &BTreeMap::new(), Engine::Postgres, version, None, Update::Off).is_err());
        }
    }
}
