use std::fs;
use std::path::PathBuf;

use app::support::startup;
use laravel::config::Env;

fn checkout(name: &str, files: &[&str]) -> PathBuf {
    let root = std::env::temp_dir().join(format!("rizzy-startup-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    for file in files {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }
    fs::create_dir_all(&root).unwrap();
    root
}

fn configured() -> Env {
    [
        ("APP_KEY", "base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="),
        ("DB_CONNECTION", "sqlite"),
        (
            "DATABASE_URL",
            "sqlite://storage/app/database.sqlite?mode=rwc&journal_mode=wal",
        ),
    ]
    .into_iter()
    .collect()
}

#[test]
fn a_fresh_clone_names_everything_that_is_missing() {
    let root = checkout("fresh", &[]);

    let problems = startup::check(&Env::from_iter([("PATH", "/usr/bin")]), &root);

    assert_eq!(problems.fatal.len(), 2, "{:?}", problems.fatal);
    assert!(problems.fatal[0].contains("no .env"));
    assert!(problems.fatal[1].contains("DB_CONNECTION"));
    assert_eq!(problems.warnings.len(), 1);
}

#[test]
fn an_unmigrated_sqlite_database_stops_the_start() {
    let root = checkout("unmigrated", &[".env", "public/build/manifest.json"]);

    let problems = startup::check(&configured(), &root);

    assert_eq!(problems.fatal.len(), 1);
    assert!(problems.fatal[0].contains("storage/app/database.sqlite"));
}

#[test]
fn a_prepared_checkout_starts_cleanly() {
    let root = checkout(
        "prepared",
        &[
            ".env",
            "storage/app/database.sqlite",
            "public/build/.vite/manifest.json",
        ],
    );

    let problems = startup::check(&configured(), &root);

    assert!(problems.fatal.is_empty(), "{:?}", problems.fatal);
    assert!(problems.warnings.is_empty());
}

#[test]
fn a_running_vite_server_counts_as_built_assets() {
    let root = checkout("vite", &[".env", "storage/app/database.sqlite", "public/hot"]);

    assert!(startup::check(&configured(), &root).warnings.is_empty());
}

#[test]
fn mariadb_needs_no_local_database_file() {
    let root = checkout("mariadb", &["public/hot"]);
    let env: Env = [
        ("APP_KEY", "base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="),
        ("DB_CONNECTION", "mariadb"),
        ("DATABASE_URL", "mariadb://rizzy:rizzy@127.0.0.1:3306/rizzy"),
    ]
    .into_iter()
    .collect();

    assert!(startup::check(&env, &root).fatal.is_empty());
}
