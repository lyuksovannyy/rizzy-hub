//! A service called Wiki on a machine whose engine is `tests/fixtures/podman`.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use app::config::hub::Hub;
use app::models::{Deployment, Project, Service, User};
use app::support::deploys::{self, Action};
use app::support::rollouts;
use laravel::foundation::ApplicationBuilder;
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

/// Where the stand-in finds its files: one folder for each service, named after its `app_name`,
/// and `containers` beside them.
static BIN: LazyLock<PathBuf> = LazyLock::new(|| machine("podman"));

/// The same with a Podman from before 5.1.
static OLD: LazyLock<PathBuf> = LazyLock::new(|| {
    let dir = machine("old-podman");
    std::fs::write(dir.join("version"), "4.9.3\n").unwrap();
    dir
});

fn machine(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rizzy-wiki-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("containers")).unwrap();
    // A link: a script written here could still be open for writing when it is run.
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/podman");
    std::os::unix::fs::symlink(script, dir.join("podman")).unwrap();
    dir
}

pub fn old_podman() -> PathBuf {
    OLD.join("podman")
}

/// A data folder for one application. Every test's rows count from 1, and a restore works in a folder
/// named after its row.
fn data_dir() -> String {
    static APPS: AtomicU32 = AtomicU32::new(0);

    let app = APPS.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rizzy-wiki-data-{}-{app}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir.to_string_lossy().into_owned()
}

pub fn configured() -> ApplicationBuilder {
    app::testing::configure()
        .with_env("HUB_PODMAN", BIN.join("podman").to_string_lossy())
        .with_env("HUB_DATA_DIR", data_dir())
}

pub fn hub() -> Application {
    configured().create()
}

/// The same with a database file of its own, where two tasks can write at the same moment.
pub fn hub_with_a_file() -> Application {
    let url = format!(
        "sqlite://{}?mode=rwc&journal_mode=wal",
        BIN.join("hub.sqlite").display()
    );

    app::testing::without_refresh()
        .with_envs([("DB_CONNECTION", "sqlite"), ("DATABASE_URL", &url)])
        .with_env("HUB_DATA_DIR", data_dir())
        .with_env("HUB_PODMAN", BIN.join("podman").to_string_lossy())
        .create()
}

/// Lets a deploy reach its commit while somebody's save of the service, which replaces `old` by `new`
/// in its Compose file, is about to go through. Answers with the ended deploy.
pub async fn commit_during_a_save(
    wiki: &Wiki,
    mut deployment: Deployment,
    old: &str,
    new: &str,
) -> laravel::Result<Deployment> {
    let id = wiki.service.id;
    let edited = wiki.service().await?.compose.replace(old, new);
    let mut save = laravel::db::begin().await?;
    laravel::db::query!(save, "UPDATE services SET compose = {edited} WHERE id = {id}")
        .update()
        .await?;
    let (hub, row) = (wiki.hub(), deployment.id);
    let settling = laravel::task::spawn(async move { rollouts::settle(&hub, &mut deployment, String::new()).await });
    // Long enough for the hub to read what is saved and to want to write.
    laravel::task::sleep(Duration::from_millis(700)).await;
    save.commit().await?;
    settling.await??;

    Deployment::find_or_fail(row).await
}

pub async fn unlocked(app: &Application) -> laravel::Result<TestResponse> {
    create!(User {
        name: "Egor",
        email: "egor@example.test",
        password: "correct-horse"
    })
    .await?;
    let login = app
        .post("/login")
        .form([("email", "egor@example.test"), ("password", "correct-horse")])
        .await;

    Ok(app
        .post("/unlock")
        .with_cookies_from(&login)
        .form([("password", "correct-horse")])
        .await)
}

pub async fn until(mut done: impl AsyncFnMut() -> laravel::Result<bool>) -> laravel::Result<()> {
    for _ in 0..1500 {
        if done().await? {
            return Ok(());
        }
        laravel::task::sleep(Duration::from_millis(20)).await;
    }
    panic!("it never happened");
}

pub struct Wiki {
    pub app: Application,
    pub service: Service,
    pub dir: PathBuf,
}

impl Wiki {
    pub async fn new(app: &Application) -> laravel::Result<Self> {
        Self::on(app, &BIN.join("podman")).await
    }

    /// On the machine whose engine is this stand-in.
    pub async fn on(app: &Application, podman: &Path) -> laravel::Result<Self> {
        let project = create!(Project { name: "Lab" }).await?;
        let app_name = Service::app_name_for("Wiki");
        let dir = podman.with_file_name(&app_name);
        std::fs::create_dir_all(&dir)?;
        let service = create!(Service {
            project: &project,
            name: "Wiki",
            compose: "",
            app_name,
        })
        .await?;
        let wiki = Self {
            app: app.clone(),
            service,
            dir,
        };
        wiki.image("db");

        Ok(wiki)
    }

    pub fn hub(&self) -> Hub {
        self.app.config().section::<Hub>().clone()
    }

    /// Gives the image of a service a new version, whose ID this answers.
    pub fn image(&self, service: &str) -> String {
        let id = hub_ops::hex(32);
        self.put(&format!("image-{service}"), &id);

        id
    }

    /// Saves another version of the service: its Compose file and variables name it, and the
    /// `web` image's name leads to another image, whose ID this answers.
    pub async fn save(&self, version: &str) -> laravel::Result<String> {
        let id = self.image("web");
        self.save_compose(
            version,
            "  db:\n    image: APP-db:1\n  web:\n    image: APP-web:latest\n    depends_on: [db]\n",
        )
        .await?;

        Ok(id)
    }

    /// Saves these `services:`, where `APP` begins the name of an image of this service.
    pub async fn save_compose(&self, version: &str, services: &str) -> laravel::Result<()> {
        let services = services.replace("APP", &format!("registry.test/{}", self.service.app_name));
        let mut service = self.service().await?;
        update!(service {
            compose: format!("# {version}\nservices:\n{services}"),
            env: Some(format!("VERSION={version}\nPASSWORD=secret-of-{version}\n")),
        })
        .await
    }

    pub async fn deploy(&self) -> laravel::Result<Deployment> {
        let deployment = deploys::start(&self.service().await?, Action::Deploy, self.hub()).await?;
        self.ended(deployment.id).await
    }

    /// Saves and deploys a version: the deployment and the ID of its `web` image.
    pub async fn release(&self, version: &str) -> laravel::Result<(Deployment, String)> {
        let id = self.save(version).await?;
        let deployment = self.deploy().await?;
        assert_eq!(deployment.status, "succeeded", "{}", deployment.log.unwrap_or_default());

        Ok((deployment, id))
    }

    pub async fn ended(&self, id: u64) -> laravel::Result<Deployment> {
        until(async || Ok(!Deployment::find_or_fail(id).await?.is_active())).await?;
        Deployment::find_or_fail(id).await
    }

    pub async fn service(&self) -> laravel::Result<Service> {
        Service::find_or_fail(self.service.id).await
    }

    pub async fn latest(&self) -> laravel::Result<Deployment> {
        let latest = Deployment::query().order_by(Deployment::id.desc()).first().await?;
        Ok(latest.expect("something was deployed"))
    }

    fn machine(&self) -> PathBuf {
        self.dir.with_file_name("containers")
    }

    /// Where the stand-in keeps a container.
    pub fn path(&self, name: &str) -> PathBuf {
        let app_name = &self.service.app_name;
        let name = match name.split_once('.') {
            Some((on_trial, service)) => format!("{on_trial}.{app_name}-{service}"),
            None => format!("{app_name}-{name}"),
        };
        self.machine().join(name)
    }

    /// One thing the stand-in knows about the container of a service, or of `next.<service>`.
    pub fn about(&self, container: &str, what: &str) -> Option<String> {
        let text = std::fs::read_to_string(self.path(container).join(what)).ok()?;
        Some(text.trim().to_owned())
    }

    pub fn forget(&self, container: &str) {
        std::fs::remove_dir_all(self.path(container)).unwrap();
    }

    /// The names the service's containers have, without its own.
    pub fn containers(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.machine())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.contains(&self.service.app_name))
            .map(|name| name.replace(&format!("{}-", self.service.app_name), ""))
            .collect();
        names.sort();
        names
    }

    /// The image the container of a service runs.
    pub fn runs(&self, service: &str) -> Option<String> {
        self.about(service, "state").filter(|state| state == "running")?;
        self.about(service, "image")
    }

    pub fn calls(&self) -> Vec<String> {
        let calls = std::fs::read_to_string(self.dir.join("calls")).unwrap_or_default();
        calls.lines().map(str::to_owned).collect()
    }

    pub fn put(&self, file: &str, text: &str) {
        std::fs::write(self.dir.join(file), format!("{text}\n")).unwrap();
    }

    pub fn take(&self, file: &str) {
        std::fs::remove_file(self.dir.join(file)).unwrap();
    }

    pub async fn until_called(&self, part: &str) -> laravel::Result<()> {
        until(async || Ok(self.calls().iter().any(|call| call.contains(part)))).await
    }

    pub async fn post(&self, session: &TestResponse, path: &str) {
        self.app
            .post(path)
            .with_cookies_from(session)
            .from(&format!("/services/{}?tab=deployments", self.service.uuid))
            .await
            .assert_redirect();
    }
}

/// Takes an image off the machine.
pub fn remove_image(image: &str) {
    let known = std::fs::read_to_string(BIN.join("gone")).unwrap_or_default();
    std::fs::write(BIN.join("gone"), format!("{known}{image}\n")).unwrap();
}

pub fn is_gone(image: &str) -> bool {
    std::fs::read_to_string(BIN.join("gone"))
        .unwrap_or_default()
        .lines()
        .any(|line| line == image)
}
