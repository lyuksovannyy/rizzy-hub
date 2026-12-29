//! Databases: the ones the hub runs itself, and consistent dumps of any database container,
//! whether the hub started it or found it in a Compose file.
//!
//! A dump runs the engine's own tool inside the container and reads the credentials the way the
//! image did when it started, from the container's environment or the files that names, so it
//! works the same for both kinds and no password crosses SSH.

use std::net::Ipv4Addr;

use serde::Serialize;

use crate::compose::{PULL_TIMEOUT, Step};
use crate::{OpsError, Result, Runtime, hex, is_valid_name};

pub use crate::labels::DATABASE_LABEL;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    #[serde(rename = "mariadb")]
    MariaDb,
    #[serde(rename = "mysql")]
    MySql,
    Postgres,
    #[serde(rename = "mongodb")]
    MongoDb,
    Redis,
    Valkey,
}

impl Engine {
    /// Every engine the hub recognises.
    pub const ALL: [Engine; 6] = [
        Engine::Postgres,
        Engine::MariaDb,
        Engine::MySql,
        Engine::MongoDb,
        Engine::Redis,
        Engine::Valkey,
    ];

    /// The ones it adds to a Compose file. MySQL is only recognised, for the containers that run it.
    pub const OFFERED: [Engine; 5] = [
        Engine::Postgres,
        Engine::MariaDb,
        Engine::MongoDb,
        Engine::Redis,
        Engine::Valkey,
    ];

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|engine| engine.key() == key)
    }

    pub fn key(self) -> &'static str {
        match self {
            Engine::MariaDb => "mariadb",
            Engine::MySql => "mysql",
            Engine::Postgres => "postgres",
            Engine::MongoDb => "mongodb",
            Engine::Redis => "redis",
            Engine::Valkey => "valkey",
        }
    }

    /// Its logo's name in the panel's set, as in `brand:postgresql`.
    pub fn brand(self) -> &'static str {
        match self {
            Engine::Postgres => "postgresql",
            _ => self.key(),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Engine::MariaDb => "MariaDB",
            Engine::MySql => "MySQL",
            Engine::Postgres => "PostgreSQL",
            Engine::MongoDb => "MongoDB",
            Engine::Redis => "Redis",
            Engine::Valkey => "Valkey",
        }
    }

    /// Recognises the official images (and Postgres images built on them) by name. Images
    /// that configure themselves differently, such as Bitnami's, are left alone because the
    /// dump couldn't find their credentials...
    pub fn detect(image: &str) -> Option<Self> {
        let without_digest = image.split('@').next().unwrap_or(image);
        let path = without_digest.rsplit('/').next().unwrap_or(without_digest);
        let name = path.split(':').next().unwrap_or(path);
        let official = !image.contains('/')
            || without_digest.starts_with("docker.io/library/")
            || without_digest.starts_with("library/");

        match name {
            "mariadb" => Some(Engine::MariaDb),
            "mysql" if official => Some(Engine::MySql),
            "postgres" if official => Some(Engine::Postgres),
            "postgis" | "pgvector" => Some(Engine::Postgres),
            "mongo" if official => Some(Engine::MongoDb),
            "redis" if official => Some(Engine::Redis),
            "valkey" if is_valkeys_own(without_digest) => Some(Engine::Valkey),
            _ => None,
        }
    }

    /// Used when the registry can't be asked for the newest release. A full one: a shorter tag
    /// moves on by itself.
    pub fn default_version(self) -> &'static str {
        match self {
            Engine::MariaDb => "11.8.10",
            Engine::MySql => "8.4.13",
            Engine::Postgres => "18.7",
            Engine::MongoDb => "8.0.40",
            Engine::Redis => "8.12.2",
            Engine::Valkey => "9.2.2",
        }
    }

    /// The numbers of a tag within which the engine keeps the form of its data: `[17]` of
    /// `17.2-alpine` and of pgvector's `0.8.0-pg17`.
    pub fn data_line(self, tag: &str) -> Option<Vec<u32>> {
        let release = tag
            .split('-')
            .find_map(|part| part.strip_prefix("pg"))
            .or_else(|| tag.split('-').next())?;
        let parts = if self == Engine::MariaDb { 2 } else { 1 };

        release.split('.').take(parts).map(|part| part.parse().ok()).collect()
    }

    pub fn image(self, version: &str) -> String {
        format!("{}:{version}", self.repository())
    }

    /// Where its image lives, without a tag.
    pub fn repository(self) -> &'static str {
        match self {
            Engine::MariaDb => "docker.io/library/mariadb",
            Engine::MySql => "docker.io/library/mysql",
            Engine::Postgres => "docker.io/library/postgres",
            Engine::MongoDb => "docker.io/library/mongo",
            Engine::Redis => "docker.io/library/redis",
            Engine::Valkey => "docker.io/valkey/valkey",
        }
    }

    pub fn port(self) -> u16 {
        match self {
            Engine::MariaDb | Engine::MySql => 3306,
            Engine::Postgres => 5432,
            Engine::MongoDb => 27017,
            Engine::Redis | Engine::Valkey => 6379,
        }
    }

    pub fn scheme(self) -> &'static str {
        match self {
            Engine::MariaDb | Engine::MySql => "mysql",
            Engine::Postgres => "postgres",
            Engine::MongoDb => "mongodb",
            // What every client library reads, Valkey's own included.
            Engine::Redis | Engine::Valkey => "redis",
        }
    }

    /// What a dump file is called after the database it came from. `None` for an engine without
    /// a dump, like every method about dumps: its data is copied with its volume.
    pub fn dump_extension(self) -> Option<&'static str> {
        match self {
            Engine::MongoDb => Some("archive.gz"),
            Engine::MariaDb | Engine::MySql | Engine::Postgres => Some("sql"),
            Engine::Redis | Engine::Valkey => None,
        }
    }

    /// The program that writes the dump, in words for the user.
    pub fn dump_tool(self) -> Option<&'static str> {
        match self {
            Engine::MariaDb => Some("mariadb-dump"),
            Engine::MySql => Some("mysqldump"),
            Engine::Postgres => Some("pg_dumpall"),
            Engine::MongoDb => Some("mongodump"),
            Engine::Redis | Engine::Valkey => None,
        }
    }

    /// The shell script `podman exec` runs to write a consistent dump to stdout. It is a fixed
    /// string: nothing from the user is ever spliced into it.
    pub fn dump_script(self) -> Option<&'static str> {
        match self {
            Engine::MariaDb | Engine::MySql => Some(MYSQL_DUMP),
            Engine::Postgres => Some(POSTGRES_DUMP),
            Engine::MongoDb => Some(MONGO_DUMP),
            Engine::Redis | Engine::Valkey => None,
        }
    }

    /// Reads a dump from stdin into a freshly initialised container: the counterpart of
    /// `dump_script`. Postgres reports the roles and databases its own start-up already made as
    /// errors and carries on, which is what makes loading into a fresh container work...
    pub fn load_script(self) -> Option<&'static str> {
        match self {
            Engine::MariaDb | Engine::MySql => Some(MYSQL_LOAD),
            Engine::Postgres => Some(POSTGRES_LOAD),
            Engine::MongoDb => Some(MONGO_LOAD),
            Engine::Redis | Engine::Valkey => None,
        }
    }

    /// Succeeds once the real server answers. The official images run a temporary server while
    /// they initialise, so the script also waits for the server to be the container's first
    /// process, which only happens when initialisation is over.
    pub fn ready_script(self) -> Option<&'static str> {
        match self {
            Engine::MariaDb | Engine::MySql => Some(MYSQL_READY),
            Engine::Postgres => Some(POSTGRES_READY),
            Engine::MongoDb => Some(MONGO_READY),
            Engine::Redis | Engine::Valkey => None,
        }
    }

    pub fn data_dir(self, version: &str) -> &'static str {
        match self {
            Engine::MariaDb | Engine::MySql => "/var/lib/mysql",
            // Postgres 18 images keep data in a versioned directory under this one...
            Engine::Postgres if major(version).is_none_or(|v| v >= 18) => "/var/lib/postgresql",
            Engine::Postgres => "/var/lib/postgresql/data",
            Engine::MongoDb => "/data/db",
            Engine::Redis | Engine::Valkey => "/data",
        }
    }
}

fn is_valkeys_own(image: &str) -> bool {
    image
        .strip_prefix("docker.io/")
        .unwrap_or(image)
        .starts_with("valkey/valkey")
}

/// `setting NAME` prints a setting of the official images: `$NAME`, or what the file named by
/// `$NAME_FILE` holds, which is how Compose secrets reach them.
macro_rules! settings {
    () => {
        r#"set -e
setting() {
  eval "value=\"\${$1:-}\" file=\"\${$1_FILE:-}\""
  if [ -z "$value" ] && [ -n "$file" ]; then value="$(cat "$file")"; fi
  printf %s "$value"
}
"#
    };
}

macro_rules! mysql_login {
    () => {
        concat!(
            settings!(),
            r#"mysql_setting() {
  value="$(setting "MARIADB_$1")"
  [ -n "$value" ] || value="$(setting "MYSQL_$1")"
  printf %s "$value"
}
u=root
p="$(mysql_setting ROOT_PASSWORD)"
if [ -z "$p" ]; then
  u="$(mysql_setting USER)"
  p="$(mysql_setting PASSWORD)"
fi
db="$(mysql_setting DATABASE)"
"#
        )
    };
}

macro_rules! postgres_login {
    () => {
        concat!(
            settings!(),
            r#"u="$(setting POSTGRES_USER)"
u="${u:-postgres}"
"#
        )
    };
}

macro_rules! mongo_login {
    () => {
        concat!(
            settings!(),
            r#"set --
u="$(setting MONGO_INITDB_ROOT_USERNAME)"
p="$(setting MONGO_INITDB_ROOT_PASSWORD)"
if [ -n "$u" ]; then
  set -- --username "$u" --password "$p" --authenticationDatabase admin
fi
"#
        )
    };
}

const MYSQL_DUMP: &str = concat!(
    mysql_login!(),
    r#"tool=$(command -v mariadb-dump || command -v mysqldump)
MYSQL_PWD="$p" exec "$tool" -u"$u" --single-transaction --routines --events --all-databases"#
);

const MYSQL_LOAD: &str = concat!(
    mysql_login!(),
    r#"tool=$(command -v mariadb || command -v mysql)
MYSQL_PWD="$p" exec "$tool" -u"$u""#
);

const MYSQL_READY: &str = concat!(
    r#"case "$(cat /proc/1/comm)" in mariadbd|mysqld) ;; *) exit 1 ;; esac
"#,
    mysql_login!(),
    r#"tool=$(command -v mariadb-admin || command -v mysqladmin)
MYSQL_PWD="$p" exec "$tool" -u"$u" --protocol=tcp -h127.0.0.1 ping"#
);

/// The hub's own database: only the one database its connection uses, so loading it into a
/// new MariaDB keeps that server's users and passwords.
pub const HUB_MARIADB_DUMP: &str = concat!(
    mysql_login!(),
    r#"tool=$(command -v mariadb-dump || command -v mysqldump)
MYSQL_PWD="$p" exec "$tool" -u"$u" --single-transaction --no-tablespaces "$db""#
);

pub const HUB_MARIADB_LOAD: &str = concat!(
    mysql_login!(),
    r#"tool=$(command -v mariadb || command -v mysql)
MYSQL_PWD="$p" exec "$tool" -u"$u" "$db""#
);

const POSTGRES_DUMP: &str = concat!(postgres_login!(), r#"exec pg_dumpall -U "$u""#);

const POSTGRES_LOAD: &str = concat!(postgres_login!(), r#"exec psql -q -U "$u" -d postgres -o /dev/null"#);

const POSTGRES_READY: &str = concat!(
    r#"[ "$(cat /proc/1/comm)" = postgres ] || exit 1
"#,
    postgres_login!(),
    r#"exec pg_isready -q -h 127.0.0.1 -U "$u""#
);

const MONGO_DUMP: &str = concat!(mongo_login!(), r#"exec mongodump --archive --gzip --quiet "$@""#);

const MONGO_LOAD: &str = concat!(
    mongo_login!(),
    r#"exec mongorestore --archive --gzip --drop --quiet "$@""#
);

const MONGO_READY: &str = r#"[ "$(cat /proc/1/comm)" = mongod ] || exit 1
exec mongosh --quiet --eval "db.adminCommand({ ping: 1 })""#;

fn major(version: &str) -> Option<u32> {
    version.split(['.', '-']).next()?.parse().ok()
}

/// A database container the hub runs: one per database, with one named volume for its data.
#[derive(Debug, Clone)]
pub struct ManagedDatabase {
    pub container: String,
    pub engine: Engine,
    pub version: String,
    /// The network shared with the project's services on the same machine.
    pub network: String,
    /// Also listen on this address and port, such as the server's WireGuard address...
    pub publish: Option<(Ipv4Addr, u16)>,
    pub database: String,
    pub username: String,
    pub password: String,
    pub root_password: String,
    /// The engine on the machine the database runs on.
    pub runtime: Runtime,
}

impl ManagedDatabase {
    pub fn volume(&self) -> String {
        format!("{}-data", self.container)
    }

    /// Creates the network and volume if missing, pulls the image and (re)starts the container.
    /// The data volume survives a redeploy.
    pub fn deploy_steps(&self) -> Result<Vec<Step>> {
        self.validate()?;
        let label = format!("{DATABASE_LABEL}={}", self.container);
        let image = self.engine.image(&self.version);

        let mut pull = Step::new(format!("Pull {image}"), vec!["pull".into(), image.clone()]);
        pull.timeout = PULL_TIMEOUT;

        let mut steps = vec![
            self.runtime.create_network(&self.network, None),
            self.runtime.create_volume(&self.volume(), &label),
            pull,
        ];
        if !self.runtime.replaces_by_itself() {
            steps.push(
                Step::new(
                    format!("Replace {}", self.container),
                    strings(&["rm", "--force", "--volumes", &self.container]),
                )
                .tolerant(),
            );
        }
        steps.push(Step::new(format!("Start {}", self.container), self.run_args(&label, &image)).with_env(self.env()));

        Ok(steps)
    }

    /// Removes the container, and the data with it only when `volume` is set.
    pub fn remove_steps(&self, volume: bool) -> Vec<Step> {
        let mut steps = vec![Step::new(
            format!("Remove {}", self.container),
            strings(&["rm", "--force", "--volumes", &self.container]),
        )];
        if volume {
            steps.push(
                Step::new(
                    format!("Volume {}", self.volume()),
                    strings(&["volume", "rm", &self.volume()]),
                )
                .tolerant(),
            );
        }
        steps
    }

    fn run_args(&self, label: &str, image: &str) -> Vec<String> {
        let mut run = self.runtime.run_detached();
        run.extend(strings(&["--restart", "always", "--name", &self.container]));
        run.extend(["--network".into(), self.network.clone()]);
        run.extend(["--label".into(), label.to_owned()]);
        run.extend([
            "--volume".into(),
            format!("{}:{}", self.volume(), self.engine.data_dir(&self.version)),
        ]);
        if let Some((ip, port)) = self.publish {
            run.extend(["--publish".into(), format!("{ip}:{port}:{}", self.engine.port())]);
        }
        run.push(image.to_owned());
        run
    }

    fn env(&self) -> Vec<(String, String)> {
        let (db, user, pass) = (self.database.clone(), self.username.clone(), self.password.clone());
        let env = match self.engine {
            Engine::MariaDb => vec![
                ("MARIADB_ROOT_PASSWORD", self.root_password.clone()),
                ("MARIADB_DATABASE", db),
                ("MARIADB_USER", user),
                ("MARIADB_PASSWORD", pass),
            ],
            Engine::MySql => vec![
                ("MYSQL_ROOT_PASSWORD", self.root_password.clone()),
                ("MYSQL_DATABASE", db),
                ("MYSQL_USER", user),
                ("MYSQL_PASSWORD", pass),
            ],
            Engine::Postgres => vec![
                ("POSTGRES_DB", db),
                ("POSTGRES_USER", user),
                ("POSTGRES_PASSWORD", pass),
            ],
            Engine::MongoDb => vec![
                ("MONGO_INITDB_DATABASE", db),
                ("MONGO_INITDB_ROOT_USERNAME", user),
                ("MONGO_INITDB_ROOT_PASSWORD", pass),
            ],
            // `validate` refuses them: they only run inside a Compose file.
            Engine::Redis | Engine::Valkey => Vec::new(),
        };

        env.into_iter().map(|(key, value)| (key.to_owned(), value)).collect()
    }

    fn validate(&self) -> Result<()> {
        let checks = [
            ("container name", &self.container, is_valid_name(&self.container)),
            ("network name", &self.network, is_valid_name(&self.network)),
            (
                "engine",
                &self.engine.key().to_owned(),
                self.engine.dump_script().is_some(),
            ),
            ("version", &self.version, is_valid_version(&self.version)),
            ("database name", &self.database, is_valid_identifier(&self.database)),
            ("username", &self.username, is_valid_identifier(&self.username)),
            ("password", &self.password, is_valid_secret(&self.password)),
            (
                "root password",
                &self.root_password,
                is_valid_secret(&self.root_password),
            ),
        ];

        match checks.into_iter().find(|(_, _, ok)| !ok) {
            Some((what, value, _)) => Err(OpsError::Invalid {
                what,
                value: if what.contains("password") {
                    "[redacted]".into()
                } else {
                    value.clone()
                },
            }),
            None => Ok(()),
        }
    }
}

/// A password for a new database: hex, so it needs no escaping in a URL or an env file.
pub fn generate_secret() -> String {
    hex(24)
}

/// An image tag, such as `11.8` or `16-alpine`.
pub fn is_valid_version(version: &str) -> bool {
    version.len() <= 128
        && version.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// A database or user name every engine accepts unquoted.
pub fn is_valid_identifier(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_valid_secret(secret: &str) -> bool {
    secret.len() >= 16 && secret.chars().all(|c| c.is_ascii_alphanumeric())
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn postgres() -> ManagedDatabase {
        ManagedDatabase {
            container: "main-db-a1b2c3".into(),
            engine: Engine::Postgres,
            version: "18".into(),
            network: "rizzy-project-1".into(),
            publish: Some(("10.213.7.2".parse().unwrap(), 5433)),
            database: "app".into(),
            username: "app".into(),
            password: generate_secret(),
            root_password: generate_secret(),
            runtime: Runtime::Podman,
        }
    }

    #[test]
    fn official_images_are_recognised_and_lookalikes_are_not() {
        assert_eq!(Engine::detect("mariadb:11"), Some(Engine::MariaDb));
        assert_eq!(
            Engine::detect("docker.io/library/postgres:16-alpine"),
            Some(Engine::Postgres)
        );
        assert_eq!(Engine::detect("postgis/postgis:16-3.4"), Some(Engine::Postgres));
        assert_eq!(Engine::detect("mysql@sha256:abc"), Some(Engine::MySql));
        assert_eq!(Engine::detect("mongo:7"), Some(Engine::MongoDb));
        assert_eq!(Engine::detect("redis:8.4-alpine"), Some(Engine::Redis));
        assert_eq!(Engine::detect("docker.io/valkey/valkey:9.0.1"), Some(Engine::Valkey));
        assert_eq!(Engine::detect("valkey/valkey@sha256:abc"), Some(Engine::Valkey));
        assert_eq!(Engine::detect("ghcr.io/me/valkey:9"), None);
        assert_eq!(Engine::detect("valkey/valkey-bundle:9"), None);
        assert_eq!(Engine::detect("redis/redis-stack:7"), None);
        assert_eq!(Engine::detect("bitnami/redis:8"), None);
        assert_eq!(Engine::detect("bitnami/postgresql:16"), None);
        assert_eq!(Engine::detect("bitnami/mongodb:7"), None);
        assert_eq!(Engine::detect("nginx:1.27"), None);
    }

    #[test]
    fn deploy_keeps_data_in_a_named_volume_and_listens_only_where_asked() {
        let database = postgres();
        let steps = database.deploy_steps().unwrap();
        let run = &steps.last().unwrap().args;

        assert_eq!(steps[1].args.last().unwrap(), "main-db-a1b2c3-data");
        assert!(
            run.windows(2)
                .any(|w| w == ["--volume", "main-db-a1b2c3-data:/var/lib/postgresql"])
        );
        assert!(run.windows(2).any(|w| w == ["--publish", "10.213.7.2:5433:5432"]));
        assert!(run.windows(2).any(|w| w == ["--restart", "always"]));
        assert_eq!(run.last().unwrap(), "docker.io/library/postgres:18");

        let password = &database.password;
        assert!(
            steps
                .last()
                .unwrap()
                .env
                .contains(&("POSTGRES_PASSWORD".into(), password.clone()))
        );
        assert!(
            !run.iter().any(|arg| arg.contains(password)),
            "it would show in process lists"
        );
    }

    #[test]
    fn a_container_of_the_same_name_goes_before_the_new_one_starts() {
        let mut database = postgres();
        let step = |database: &ManagedDatabase, from_the_end: usize| {
            let steps = database.deploy_steps().unwrap();
            steps[steps.len() - from_the_end].args.clone()
        };
        assert!(step(&database, 1).starts_with(&strings(&["run", "--detach", "--replace"])));
        assert_eq!(step(&database, 2)[0], "pull");

        database.runtime = Runtime::Docker;
        assert!(!step(&database, 1).contains(&"--replace".to_owned()));
        assert_eq!(step(&database, 2), ["rm", "--force", "--volumes", "main-db-a1b2c3"]);
    }

    /// Runs the login part of a script the way a container would, and prints what it found.
    fn login(script: &str, found: &str, env: &[(&str, &str)]) -> String {
        let output = std::process::Command::new("sh")
            .args(["-c", &format!("{script}\nprintf %s \"{found}\"")])
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap())
            .envs(env.iter().copied())
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");

        String::from_utf8(output.stdout).unwrap()
    }

    #[test]
    fn credentials_kept_in_files_are_found() {
        let file = std::env::temp_dir().join(format!("rizzy-secret-{}", hex(6)));
        std::fs::write(&file, "it's $a \"secret\"\n").unwrap();
        let path = file.to_str().unwrap();

        let root = [("MYSQL_ROOT_PASSWORD_FILE", path), ("MARIADB_PASSWORD", "other")];
        assert_eq!(login(mysql_login!(), "$u $p", &root), "root it's $a \"secret\"");
        let user = [("MARIADB_USER", "app"), ("MARIADB_PASSWORD_FILE", path)];
        assert_eq!(login(mysql_login!(), "$u $p", &user), "app it's $a \"secret\"");
        let postgres = [("POSTGRES_USER_FILE", path)];
        assert_eq!(login(postgres_login!(), "$u", &postgres), "it's $a \"secret\"");
        assert_eq!(login(postgres_login!(), "$u", &[]), "postgres");
        let mongo = [
            ("MONGO_INITDB_ROOT_USERNAME", "app"),
            ("MONGO_INITDB_ROOT_PASSWORD_FILE", path),
        ];
        assert_eq!(
            login(mongo_login!(), "$*", &mongo),
            "--username app --password it's $a \"secret\" --authenticationDatabase admin"
        );
        assert_eq!(login(mongo_login!(), "$#", &[]), "0");

        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn older_postgres_keeps_the_old_data_directory() {
        let mut db = postgres();
        db.version = "16-alpine".into();
        let steps = db.deploy_steps().unwrap();
        let run = &steps.last().unwrap().args;

        assert!(
            run.windows(2)
                .any(|w| w == ["--volume", "main-db-a1b2c3-data:/var/lib/postgresql/data"])
        );
    }

    #[test]
    fn unsafe_values_are_refused_before_podman_sees_them() {
        let mut db = postgres();
        db.version = "18 --privileged".into();
        assert!(db.deploy_steps().is_err());

        let mut db = postgres();
        db.username = "app;drop".into();
        assert!(db.deploy_steps().is_err());
    }

    #[test]
    fn removal_keeps_the_data_unless_asked() {
        assert_eq!(postgres().remove_steps(false).len(), 1);
        assert_eq!(
            postgres().remove_steps(true)[1].args,
            ["volume", "rm", "main-db-a1b2c3-data"]
        );
    }

    #[test]
    fn dump_scripts_take_credentials_from_the_container() {
        for engine in Engine::ALL {
            let scripts = [engine.dump_script(), engine.load_script(), engine.ready_script()];
            assert!(
                scripts.iter().all(Option::is_some) || scripts.iter().all(Option::is_none),
                "{engine:?}"
            );
            assert_eq!(engine.dump_script().is_some(), engine.dump_extension().is_some());
            assert_eq!(engine.dump_script().is_some(), engine.dump_tool().is_some());
            for script in scripts.into_iter().flatten() {
                assert!(!script.contains('\''));
                assert!(script.contains("exec "));
            }
        }
        let dump = Engine::MariaDb.dump_script().unwrap();
        assert!(dump.contains("--single-transaction"));
        assert!(dump.ends_with("--all-databases"));
        assert!(HUB_MARIADB_DUMP.ends_with("\"$db\""));
    }

    #[test]
    fn built_in_versions_are_whole_releases() {
        for engine in Engine::ALL {
            let version = engine.default_version();
            let parts = if engine == Engine::Postgres { 2 } else { 3 };
            assert_eq!(version.split('.').count(), parts, "{engine:?}");
            assert!(version.split('.').all(|part| part.parse::<u32>().is_ok()), "{engine:?}");
        }
    }

    #[test]
    fn mysql_is_known_but_not_offered() {
        assert!(!Engine::OFFERED.contains(&Engine::MySql));
        assert_eq!(Engine::from_key("mysql"), Some(Engine::MySql));
        assert!(Engine::MySql.dump_script().is_some());
    }

    #[test]
    fn an_engine_without_a_dump_never_runs_on_its_own() {
        let database = ManagedDatabase {
            engine: Engine::Redis,
            ..postgres()
        };

        assert!(database.deploy_steps().is_err());
    }
}
