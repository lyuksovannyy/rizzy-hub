//! A fresh clone has no `.env`, key, database or built assets, and the framework only notices on
//! the first request. Checking before `serve` turns that into one message that says what to run.

use std::path::Path;

use laravel::config::Env;

pub struct Problems {
    pub fatal: Vec<String>,
    pub warnings: Vec<String>,
}

pub fn check(env: &Env, root: &Path) -> Problems {
    let mut fatal = Vec::new();
    let mut warnings = Vec::new();
    let has_dotenv = root.join(".env").is_file();

    if env.get::<String>("APP_KEY").is_none() {
        fatal.push(if has_dotenv {
            "APP_KEY is empty in .env".to_string()
        } else {
            "there is no .env file (and no APP_KEY in the environment)".to_string()
        });
    }

    match env.get::<String>("DB_CONNECTION").as_deref() {
        None => fatal.push(
            "DB_CONNECTION is not set, so the database defaults to Postgres, which this app doesn't use".to_string(),
        ),
        Some("sqlite") => {
            if let Some(file) = env.get::<String>("DATABASE_URL").as_deref().and_then(sqlite_file)
                && !root.join(file).is_file()
            {
                fatal.push(format!(
                    "the SQLite database {file} doesn't exist yet (it has never been migrated)"
                ));
            }
        }
        Some(_) => {}
    }

    let built = [
        "public/build/.vite/manifest.json",
        "public/build/manifest.json",
        "public/hot",
    ]
    .iter()
    .any(|path| root.join(path).is_file());
    if !built {
        warnings.push(
            "the frontend isn't built and Vite isn't running, so pages will fail until you run `npm run build`"
                .to_string(),
        );
    }

    Problems { fatal, warnings }
}

fn sqlite_file(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("sqlite://").or_else(|| url.strip_prefix("sqlite:"))?;
    let file = rest.split('?').next().unwrap_or_default();

    (!file.is_empty() && !file.contains(":memory:")).then_some(file)
}
