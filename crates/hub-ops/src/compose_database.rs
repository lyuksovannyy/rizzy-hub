//! Adds a database to a Compose file as text, so the user's comments, order and layout stay
//! as they wrote them. The result is checked by parsing it again before anyone sees it.

use std::collections::{BTreeMap, BTreeSet};

use crate::{Engine, Stack};

/// Why the file can't be edited safely, in words for the user.
pub type Refusal = String;

/// The Compose file with the database added, and the variables it reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatabaseDraft {
    pub compose: String,
    /// New `.env` lines. A variable already in the environment is never overwritten, so an
    /// existing database keeps the password its volume was created with.
    pub env: Vec<(String, String)>,
    /// The Compose service that runs the database.
    pub service: String,
    /// The variable the app reads to connect, when it was wired into one.
    pub url_variable: Option<String>,
}

/// Adds a pinned `engine` service, its volume and generated credentials, and gives `app` (a
/// Compose service in the file) a connection URL variable.
pub fn add_database(
    compose: &str,
    env: &BTreeMap<String, String>,
    engine: Engine,
    app: Option<&str>,
) -> Result<DatabaseDraft, Refusal> {
    let lines: Vec<&str> = compose.lines().collect();
    let services_at = top_level(&lines, "services")
        .ok_or_else(|| refuse("The file has no top-level `services:` to add the database to."))?;
    let unit = indent_unit(&lines, services_at);
    let taken: BTreeSet<String> = child_keys(&lines, services_at, unit);
    if let Some(app) = app
        && !taken.contains(app)
    {
        return Err(refuse(&format!("There is no `{app}` service in the file.")));
    }

    let service = (1..)
        .map(|n| if n == 1 { "db".to_owned() } else { format!("db{n}") })
        .find(|name| !taken.contains(name))
        .expect("some name is free");
    let prefix = service.to_uppercase();
    let var = |name: &str| format!("{prefix}_{name}");
    let volume = format!("{service}-data");

    let mut new_env = Vec::new();
    let mut want = |key: String, value: String| {
        if !env.contains_key(&key) {
            new_env.push((key, value));
        }
    };
    want(var("NAME"), "app".to_owned());
    want(var("USER"), "app".to_owned());
    want(var("PASSWORD"), crate::hex(16));
    if matches!(engine, Engine::MariaDb | Engine::MySql) {
        want(var("ROOT_PASSWORD"), crate::hex(16));
    }

    let pad = |depth: usize| " ".repeat(unit * depth);
    let mut block = vec![
        format!("{}{service}:", pad(1)),
        format!("{}image: {}", pad(2), engine.image(engine.default_version())),
        format!("{}restart: unless-stopped", pad(2)),
        format!("{}environment:", pad(2)),
    ];
    block.extend(
        engine_env(engine, &var)
            .into_iter()
            .map(|(key, value)| format!("{}{key}: \"{value}\"", pad(3))),
    );
    block.push(format!("{}volumes:", pad(2)));
    block.push(format!(
        "{}- {volume}:{}",
        pad(3),
        engine.data_dir(engine.default_version())
    ));

    let mut out: Vec<String> = lines.iter().map(|line| (*line).to_owned()).collect();
    let mut url_variable = None;

    if let Some(app) = app {
        let name = ["DATABASE_URL", &var("URL")]
            .into_iter()
            .find(|candidate| !mentions(&lines, candidate))
            .expect("the prefixed name is new")
            .to_owned();
        let url = format!(
            "{scheme}://${{{user}}}:${{{password}}}@{service}:{port}/${{{db}}}{query}",
            scheme = engine.scheme(),
            user = var("USER"),
            password = var("PASSWORD"),
            port = engine.port(),
            db = var("NAME"),
            query = if engine == Engine::MongoDb {
                "?authSource=admin"
            } else {
                ""
            },
        );
        wire(&mut out, services_at, unit, app, &name, &url)?;
        url_variable = Some(name);
    }

    let services_at = top_level_owned(&out, "services").expect("still there");
    let end = block_end(&out, services_at);
    out.splice(end..end, block);

    match top_level_owned(&out, "volumes") {
        Some(at) if out[at].trim_end() == "volumes:" => {
            let end = block_end(&out, at);
            out.insert(end, format!("{}{volume}:", pad(1)));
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

    let compose = out.join("\n") + "\n";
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
        if !is_content(line) {
            continue;
        }
        if indent(line) <= own {
            break;
        }
        end = i + 1;
    }
    end
}

fn indent_of_children(lines: &[String], at: usize) -> Option<usize> {
    lines[at + 1..block_end(lines, at)]
        .iter()
        .find(|line| is_content(line))
        .map(|line| indent(line))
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
            line.trim()
                .strip_suffix(':')
                .map(|key| key.trim_matches(['"', '\'']).to_owned())
        })
        .collect()
}

fn mentions(lines: &[&str], name: &str) -> bool {
    lines.iter().any(|line| line.contains(name))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let draft = add_database(APP, &BTreeMap::new(), Engine::Postgres, Some("web")).unwrap();

        assert_eq!(draft.service, "db");
        assert_eq!(draft.url_variable.as_deref(), Some("DATABASE_URL"));
        assert!(draft.compose.contains("# kept as written"));
        assert!(
            draft
                .compose
                .contains("    db:\n        image: docker.io/library/postgres:18\n")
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
        let first = add_database(APP, &BTreeMap::new(), Engine::MariaDb, Some("web")).unwrap();
        let env: BTreeMap<String, String> = first.env.into_iter().collect();
        let second = add_database(&first.compose, &env, Engine::MongoDb, Some("web")).unwrap();

        assert_eq!(second.service, "db2");
        assert_eq!(second.url_variable.as_deref(), Some("DB2_URL"));
        assert!(second.env.iter().all(|(key, _)| key.starts_with("DB2_")));
        assert!(second.compose.contains("db2-data:/data/db"));
    }

    #[test]
    fn list_environments_and_missing_ones_are_both_handled() {
        let list = "services:\n  app:\n    image: x\n    environment:\n      - A=1\n";
        let draft = add_database(list, &BTreeMap::new(), Engine::MySql, Some("app")).unwrap();
        assert!(draft.compose.contains("      - A=1\n      - \"DATABASE_URL=mysql://"));

        let none = "services:\n  app:\n    image: x\n";
        let draft = add_database(none, &BTreeMap::new(), Engine::Postgres, Some("app")).unwrap();
        assert!(
            draft
                .compose
                .contains("  app:\n    environment:\n      DATABASE_URL: \"postgres://")
        );
        assert!(draft.compose.ends_with("volumes:\n  db-data:\n"));
    }

    #[test]
    fn it_refuses_what_it_cannot_edit_safely() {
        assert!(add_database("version: 3\n", &BTreeMap::new(), Engine::Postgres, None).is_err());
        assert!(add_database(APP, &BTreeMap::new(), Engine::Postgres, Some("nope")).is_err());
        let inline = "services:\n  app:\n    image: x\n    environment: {A: 1}\n";
        assert!(add_database(inline, &BTreeMap::new(), Engine::Postgres, Some("app")).is_err());
    }
}
