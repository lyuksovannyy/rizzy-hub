use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use laravel::Application;
use laravel::foundation::ApplicationBuilder;

use crate::config::hub::Hub;

/// Create a fresh application for tests, reading `.env.testing` or `.env` with the overrides below.
pub fn create() -> Application {
    configure().create()
}

pub fn configure() -> ApplicationBuilder {
    without_refresh()
        .with_env("DATABASE_URL", format!("sqlite://{}?mode=rwc", database()))
        .refresh_database()
}

/// A database file no test of this process still has open. The framework gives a test's file to
/// the next test before the connection of the last one has closed, and then "database is locked"
/// ends that one while it boots.
fn database() -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    const FILES: u32 = 16;

    let open: Vec<PathBuf> = std::fs::read_dir("/proc/self/fd")
        .into_iter()
        .flatten()
        .filter_map(|file| std::fs::read_link(file.ok()?.path()).ok())
        .collect();
    let is_open = |number: u32| {
        // The framework numbers its copies of the file it is given.
        let name = format!("testing-{number}_");
        open.iter()
            .filter_map(|path| path.file_name()?.to_str())
            .any(|file| file.contains(&name))
    };
    let number = (0..FILES)
        .map(|_| NEXT.fetch_add(1, Ordering::Relaxed) % FILES)
        .find(|number| !is_open(*number))
        .unwrap_or(FILES);

    format!("storage/app/testing-{number}.sqlite")
}

/// A folder no other application of a test works in. Rows of every test count from 1, and backups,
/// restores and builds work in folders named after their row: in a shared one, one test's cleanup
/// takes the files of another.
fn data_dir() -> String {
    static APPS: AtomicU32 = AtomicU32::new(0);

    let app = APPS.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rizzy-test-data-{}-{app}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir.to_string_lossy().into_owned()
}

/// Leaves the database to the test. `refresh_database` runs a whole test on one connection, and
/// two requests can only race on connections of their own.
pub fn without_refresh() -> ApplicationBuilder {
    let app = crate::configure().for_testing(env!("CARGO_MANIFEST_DIR"));

    app.with_env("HUB_DATA_DIR", data_dir()).with_envs([
        ("APP_ENV", "testing"),
        ("APP_DEBUG", "true"),
        ("BCRYPT_ROUNDS", "4"),
        ("BROADCAST_CONNECTION", "discard"),
        ("CACHE_STORE", "memory"),
        ("FEATURE_STORE", "memory"),
        ("HUB_ACME_DIRECTORY", ""),
        // The stand-ins for Podman start nothing that could fall over a moment later.
        ("HUB_DEPLOY_WATCH_SECONDS", "0"),
        // Nor does a device keep an old address...
        ("HUB_NAME_MOVE_SECONDS", "0"),
        // Never this machine's own Podman: a test's deploy would start real containers...
        ("HUB_PODMAN", "no-podman-in-tests"),
        // Nor the network...
        ("HUB_GIT", "no-git-in-tests"),
        ("INERTIA_SSR", "false"),
        ("MAIL_MAILER", "log"),
        ("OTEL_SDK_DISABLED", "true"),
        ("QUEUE_CONNECTION", "sync"),
        ("SEARCH_ENGINE", "database"),
        ("SESSION_DRIVER", "memory"),
        ("SMS_SENDER", "log"),
        ("WORKFLOW_STORE", "memory"),
    ])
}

/// Like `create`, with a Podman that accepts everything, does nothing and remembers it for
/// `podman_calls`, and a Git that serves `https://git.example.test/` from `repositories`.
pub fn with_fake_podman() -> Application {
    static APPS: AtomicU32 = AtomicU32::new(0);

    let app = APPS.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rizzy-fake-podman-{}-{app}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("the temporary directory is writable");
    // Links, so that every test has files of its own beside them...
    let stand_in = |program: &str| {
        let link = dir.join(program);
        let script = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(program);
        std::os::unix::fs::symlink(script, &link).expect("the link is new");
        link.to_string_lossy().into_owned()
    };

    configure()
        .with_env("HUB_PODMAN", stand_in("podman"))
        .with_env("HUB_GIT", stand_in("git"))
        .with_env("HUB_DATA_DIR", dir.join("data").to_string_lossy())
        .create()
}

/// Where the fake Git of this app has its repositories.
pub fn repositories(app: &Application) -> PathBuf {
    Path::new(&app.config().section::<Hub>().git).with_file_name("repositories")
}

/// Every command the fake Podman of this app got, one line each.
pub fn podman_calls(app: &Application) -> Vec<String> {
    let podman = Path::new(&app.config().section::<Hub>().podman);

    std::fs::read_to_string(podman.with_file_name("calls"))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// Like `create`, with this machine's real Podman. Only for tests that are `#[ignore]`d.
pub fn with_real_podman() -> Application {
    configure()
        .with_env("HUB_PODMAN", "podman")
        .with_env("HUB_DEPLOY_WATCH_SECONDS", "5")
        .create()
}
