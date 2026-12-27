use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};

use laravel::Application;
use laravel::foundation::ApplicationBuilder;

use crate::config::hub::Hub;

/// Create a fresh application for tests, reading `.env.testing` or `.env` with the overrides below.
pub fn create() -> Application {
    configure().create()
}

pub fn configure() -> ApplicationBuilder {
    without_refresh().refresh_database()
}

/// Leaves the database to the test. `refresh_database` runs a whole test on one connection, and
/// two requests can only race on connections of their own.
pub fn without_refresh() -> ApplicationBuilder {
    crate::configure().for_testing(env!("CARGO_MANIFEST_DIR")).with_envs([
        ("APP_ENV", "testing"),
        ("APP_DEBUG", "true"),
        ("BCRYPT_ROUNDS", "4"),
        ("BROADCAST_CONNECTION", "discard"),
        ("CACHE_STORE", "memory"),
        ("FEATURE_STORE", "memory"),
        ("HUB_ACME_DIRECTORY", ""),
        // The stand-ins for Podman start nothing that could fall over a moment later.
        ("HUB_DEPLOY_WATCH_SECONDS", "0"),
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
/// `podman_calls`.
pub fn with_fake_podman() -> Application {
    static APPS: AtomicU32 = AtomicU32::new(0);

    let app = APPS.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rizzy-fake-podman-{}-{app}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("the temporary directory is writable");
    // A link, so that every test has a `calls` file of its own beside it...
    let podman = dir.join("podman");
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/podman");
    std::os::unix::fs::symlink(script, &podman).expect("the link is new");

    configure().with_env("HUB_PODMAN", podman.to_string_lossy()).create()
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
