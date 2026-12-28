//! Services from a public repository, and the files they use in place of the repository's.

use std::path::{Path, PathBuf};
use std::process::Command;

use app::config::hub::Hub;
use app::models::{Deployment, GitProvider, Project, Service, ServiceFile, User};
use app::support::deploys::{self, Action};
use app::support::git::{self, Opened, Reader, overrides};
use app::testing::{podman_calls, repositories, with_fake_podman};
use laravel::http::client::{self, Request};
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;

const URL: &str = "https://git.example.test/me/blog";
const COMPOSE: &str = "services:\n  web:\n    image: docker.io/library/nginx:1.27\n";
const MINE: &str = "services:\n  web:\n    image: docker.io/library/nginx:1.28-alpine\n";
const NEWER: &str = "services:\n  web:\n    image: docker.io/library/nginx:1.29\n";
const BUILT: &str = "services:\n  web:\n    build: web\n";

async fn unlocked(app: &Application) -> laravel::Result<TestResponse> {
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

/// The repository at `URL`.
struct Blog(PathBuf);

impl Blog {
    fn new(app: &Application, files: &[(&str, &str)]) -> Self {
        let folder = repositories(app).join("me/blog");
        std::fs::create_dir_all(&folder).unwrap();
        let blog = Self(folder);
        blog.git(&["init", "--quiet", "--initial-branch=main"]);
        blog.git(&["config", "uploadpack.allowFilter", "true"]);
        blog.commit(files);

        blog
    }

    fn commit(&self, files: &[(&str, &str)]) -> String {
        for (path, text) in files {
            let path = self.0.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        self.git(&["add", "."]);
        self.git(&["commit", "--quiet", "--message", "Change"]);

        self.git(&["rev-parse", "HEAD"])
    }

    fn git(&self, args: &[&str]) -> String {
        let output = Command::new("git")
            .current_dir(&self.0)
            .args(["-c", "user.name=Me", "-c", "user.email=me@example.test"])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env_remove("GIT_DIR")
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");

        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }
}

async fn service() -> laravel::Result<Service> {
    let project = create!(Project { name: "Lab" }).await?;

    create!(Service {
        project: &project,
        name: "Blog",
        app_name: "blog-abc123",
        compose: "",
    })
    .await
}

/// The service, deploying from `compose.yaml` on the main branch of `URL`.
async fn connected(app: &Application, session: &TestResponse) -> laravel::Result<Service> {
    let service = service().await?;
    connect(
        app,
        session,
        &service,
        &[("git_url", URL), ("compose_path", "compose.yaml")],
    )
    .await
    .assert_redirect_back_without_errors();

    Service::find_or_fail(service.id).await
}

async fn connect(
    app: &Application,
    session: &TestResponse,
    service: &Service,
    fields: &[(&'static str, &str)],
) -> TestResponse {
    let page = format!("/services/{}", service.uuid);

    app.put(format!("{page}/git-source"))
        .with_cookies_from(session)
        .from(&page)
        .form(
            fields
                .iter()
                .map(|(name, value)| (*name, (*value).to_owned()))
                .collect::<Vec<_>>(),
        )
        .await
}

async fn put_file(
    app: &Application,
    session: &TestResponse,
    service: &Service,
    path: &str,
    text: &str,
) -> TestResponse {
    let page = format!("/services/{}", service.uuid);

    app.put(format!("{page}/files/{path}"))
        .with_cookies_from(session)
        .from(&page)
        .form([("content", text)])
        .await
}

/// Saves `text` as somebody who has had the file open since it was `opened`.
async fn put_opened(
    app: &Application,
    session: &TestResponse,
    service: &Service,
    path: &str,
    opened: &Value,
    text: &str,
) {
    app.put(format!("/services/{}/files/{path}", service.uuid))
        .with_cookies_from(session)
        .form([("content", text), ("opened", opened["version"].as_str().unwrap())])
        .await
        .assert_redirect();
}

async fn open_file(app: &Application, session: &TestResponse, service: &Service, path: &str) -> Value {
    app.get(format!("/services/{}/files/{path}", service.uuid))
        .with_cookies_from(session)
        .await
        .json()
}

/// What the page itself says of the files the service overrides.
async fn told(app: &Application, session: &TestResponse, service: &Service) -> Value {
    app.get(format!("/services/{}", service.uuid))
        .with_cookies_from(session)
        .await
        .assert_inertia()
        .page()
        .props["git"]["overrides"]
        .clone()
}

async fn files(app: &Application, session: &TestResponse, service: &Service) -> Value {
    let answer = app
        .get(format!("/services/{}/files", service.uuid))
        .with_cookies_from(session)
        .await;
    answer.assert_ok();

    answer.json()
}

async fn deploy(app: &Application, service: &Service) -> laravel::Result<Deployment> {
    let hub = app.config().section::<Hub>().clone();
    let deployment = deploys::start(service, Action::Deploy, hub).await?;
    for _ in 0..200 {
        let deployment = Deployment::find_or_fail(deployment.id).await?;
        if deployment.finished_at.is_some() {
            return Ok(deployment);
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("the deploy never ended");
}

fn log(deployment: &Deployment) -> &str {
    deployment.log.as_deref().unwrap_or_default()
}

#[laravel::test(app = with_fake_podman)]
async fn a_public_repository_needs_no_account(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let blog = Blog::new(&app, &[("compose.yaml", COMPOSE)]);

    let service = connected(&app, &session).await?;

    assert_eq!(service.git_url.as_deref(), Some(URL));
    assert_eq!((service.git_provider_id, service.repository.as_deref()), (None, None));
    assert_eq!(service.branch.as_deref(), Some("main"), "the one it opens with");
    assert_eq!(service.compose, COMPOSE);
    assert_eq!(service.repository_compose.as_deref(), Some(COMPOSE));
    assert_eq!(service.webhook_secret.as_deref().map(String::len), Some(48));
    app.get(format!("/services/{}", service.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok();

    let commit = blog.commit(&[("compose.yaml", NEWER)]);
    let deployment = deploy(&app, &service).await?;

    assert_eq!(deployment.status, "succeeded", "{}", log(&deployment));
    assert!(log(&deployment).contains(&format!("▸ Fetch compose.yaml from {URL} (main)")));
    assert_eq!(deployment.commit.as_deref(), Some(commit.as_str()));
    assert!(podman_calls(&app).iter().any(|call| call.contains("nginx:1.29")));
    let left = app.config().section::<Hub>().data_dir().join("builds");
    assert_eq!(std::fs::read_dir(left)?.count(), 0, "no fetch leaves its folder");

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn a_source_that_changed_during_the_fetch_keeps_what_its_owner_set(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let blog = Blog::new(&app, &[("compose.yaml", COMPOSE)]);
    blog.git(&["branch", "other"]);
    let service = connected(&app, &session).await?;
    let git = PathBuf::from(&app.config().section::<Hub>().git);
    let (hold, calls) = (git.with_file_name("git-hold"), git.with_file_name("git-calls"));

    for disconnects in [false, true] {
        blog.commit(&[("compose.yaml", if disconnects { MINE } else { NEWER })]);
        let service = Service::find_or_fail(service.id).await?;
        let _ = std::fs::remove_file(&calls);
        std::fs::write(&hold, "")?;
        let hub = app.config().section::<Hub>().clone();
        let deployment = deploys::start(&service, Action::Deploy, hub).await?;
        while !calls.exists() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let mut changed = Service::find_or_fail(service.id).await?;
        if disconnects {
            update!(changed {
                git_url: None,
                branch: None,
                compose_path: None,
                commit: None,
                repository_compose: None,
                compose: "# his\n"
            })
            .await?;
        } else {
            update!(changed { branch: Some("other") }).await?;
        }
        let expected = Service::find_or_fail(service.id).await?;
        std::fs::remove_file(&hold)?;

        let mut ended = Deployment::find_or_fail(deployment.id).await?;
        while ended.finished_at.is_none() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            ended = Deployment::find_or_fail(deployment.id).await?;
        }

        assert_eq!(ended.status, "failed");
        assert!(
            log(&ended).contains("The source of this service was changed while it was fetched. Deploy again."),
            "{}",
            log(&ended)
        );
        let now = Service::find_or_fail(service.id).await?;
        assert_eq!((&now.compose, &now.commit), (&expected.compose, &expected.commit));
        assert_eq!(now.repository_compose, expected.repository_compose);
    }

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn an_address_that_is_no_public_web_address_is_refused(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    Blog::new(&app, &[("compose.yaml", COMPOSE)]);
    let service = service().await?;

    for address in [
        "https://me:secret@git.example.test/me/blog",
        "file:///etc",
        "ssh://git@git.example.test/me/blog",
        "--upload-pack=id",
        "",
        "https://git.example.test/me/nothing",
    ] {
        connect(
            &app,
            &session,
            &service,
            &[("git_url", address), ("compose_path", "compose.yaml")],
        )
        .await
        .assert_redirect_back_with_errors(&["git_url"]);
    }
    let of_blog = |field, value| [("git_url", URL), ("compose_path", "compose.yaml"), (field, value)];
    connect(&app, &session, &service, &of_blog("branch", "dev"))
        .await
        .assert_redirect_back_with_errors(&["branch"]);
    connect(&app, &session, &service, &of_blog("branch", "--all"))
        .await
        .assert_redirect_back_with_errors(&["branch"]);
    connect(&app, &session, &service, &of_blog("git_provider", "an-account"))
        .await
        .assert_redirect_back_with_errors(&["git_url"]);
    connect(
        &app,
        &session,
        &service,
        &[("git_url", URL), ("compose_path", "nope.yaml")],
    )
    .await
    .assert_redirect_back_with_errors(&["compose_path"]);

    let service = Service::find_or_fail(service.id).await?;
    assert!(service.source().is_none());

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn the_form_is_offered_branches_and_compose_files(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let blog = Blog::new(
        &app,
        &[
            ("deploy/docker-compose.prod.yml", COMPOSE),
            ("compose.yaml", COMPOSE),
            ("composer.yaml", "x"),
            ("src/main.rs", "x"),
        ],
    );
    blog.git(&["branch", "dev"]);
    let ask = async |query: &str| {
        app.get(format!("/git-files?{query}"))
            .with_cookies_from(&session)
            .await
            .json()
    };

    assert_eq!(
        ask(&format!("git_url={URL}")).await,
        json!({
            "branch": "main",
            "branches": ["dev", "main"],
            "compose_files": ["compose.yaml", "deploy/docker-compose.prod.yml"],
            "error": null,
        })
    );
    let gone = ask(&format!("git_url={URL}&branch=gone")).await;
    assert_eq!(gone["branches"], json!(["dev", "main"]));
    assert_eq!(gone["error"], "The repository has no branch gone.");
    let refused = ask("git_url=file:///etc").await;
    assert_eq!(refused["branches"], json!([]));
    assert!(refused["error"].as_str().unwrap().contains("https://"));

    Ok(())
}

#[laravel::test]
async fn both_providers_list_the_files_of_a_commit(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let entry = |path: &str, mode: &str| json!({ "path": path, "mode": mode, "type": "blob", "sha": "1f" });
    let fake = client::fake()
        .prevent_stray_requests()
        .with("*/repos/egor/blog/branches*", json!([{ "name": "main" }, { "name": "dev" }]))
        .with("*/repos/egor/blog/commits*", json!([{ "sha": "1".repeat(40) }]))
        .with("api.github.com/repos/egor/blog/git/trees/1111*", {
            json!({ "tree": [entry("compose.yml", "100644"), entry("link/compose.yml", "120000"), entry("link", "040000")], "truncated": false })
        })
        .with(
            "git.home.test/api/v1/repos/egor/blog/git/trees/1111*",
            move |request: &Request| {
                let first = !request.url().contains("page=2");
                let path = if first { "compose.yaml" } else { "app/compose.yaml" };
                client::response().json(json!({ "tree": [entry(path, "100644")], "truncated": first }))
            },
        )
        .with(
            "*/repos/egor/blog",
            json!({ "full_name": "egor/blog", "default_branch": "main", "private": true }),
        );

    for (kind, base_url, expected) in [
        ("github", "https://github.com", json!(["compose.yml"])),
        (
            "forgejo",
            "https://git.home.test",
            json!(["compose.yaml", "app/compose.yaml"]),
        ),
    ] {
        let provider = create!(GitProvider {
            name: kind,
            kind,
            base_url,
            account: "egor",
            token: "token",
        })
        .await?;
        let query = format!("git_provider={}&repository=egor/blog", provider.uuid);
        let answer: Value = app
            .get(format!("/git-files?{query}"))
            .with_cookies_from(&session)
            .await
            .json();

        assert_eq!(answer["compose_files"], expected, "{kind}: {answer}");
        assert_eq!(answer["branch"], "main");
        assert_eq!(answer["branches"], json!(["main", "dev"]));
    }
    fake.assert_sent(|request: &Request| request.header("authorization").is_some());

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn an_overridden_compose_file_stays_in_force(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let blog = Blog::new(&app, &[("compose.yaml", COMPOSE)]);
    let service = connected(&app, &session).await?;

    put_file(&app, &session, &service, "compose.yaml", "services: [")
        .await
        .assert_redirect_back_with_errors(&["content"]);
    put_file(&app, &session, &service, "compose.yaml", MINE)
        .await
        .assert_redirect();
    assert_eq!(Service::find_or_fail(service.id).await?.compose, MINE);

    let deployment = deploy(&app, &service).await?;
    assert!(log(&deployment).contains("▸ Your version of compose.yaml is used, not the repository's"));
    assert!(!log(&deployment).contains("changed since you overrode it"));

    blog.commit(&[("compose.yaml", NEWER)]);
    let deployment = deploy(&app, &service).await?;
    assert!(log(&deployment).contains("! The repository's compose.yaml changed since you overrode it"));
    let now = Service::find_or_fail(service.id).await?;
    assert_eq!(now.compose, MINE);
    assert_eq!(now.repository_compose.as_deref(), Some(NEWER));
    assert_eq!(
        files(&app, &session, &service).await["files"],
        json!([{ "path": "compose.yaml", "overridden": true, "changed": true, "added": false, "editable": true }])
    );

    app.delete(format!("/services/{}/files/compose.yaml", service.uuid))
        .with_cookies_from(&session)
        .await
        .assert_redirect();
    assert_eq!(Service::find_or_fail(service.id).await?.compose, NEWER);
    assert!(overrides(&service).await?.is_empty());

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn saving_a_text_that_was_not_edited_overrides_nothing(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    Blog::new(&app, &[("compose.yaml", &COMPOSE.replace('\n', "\r\n"))]);
    let mut service = connected(&app, &session).await?;

    assert!(
        !git::save_compose(&mut service, COMPOSE, Opened::Nothing).await?,
        "only the line endings differ"
    );
    assert!(service.compose.contains("\r\n"));

    // As a rollback leaves it...
    laravel::model::update!(service { compose: MINE }).await?;
    app.put(format!("/services/{}", service.uuid))
        .with_cookies_from(&session)
        .form([("compose", MINE), ("env", "A=1")])
        .await
        .assert_redirect();
    assert!(overrides(&service).await?.is_empty());

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn files_are_overridden_added_and_given_back(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let blog = Blog::new(
        &app,
        &[("compose.yaml", BUILT), ("web/Dockerfile", "FROM alpine:3.21\n")],
    );
    let service = connected(&app, &session).await?;
    let row = |path: &str, overridden: bool, changed: bool, added: bool| json!({ "path": path, "overridden": overridden, "changed": changed, "added": added, "editable": true });

    for (path, text) in [("web/Dockerfile", "FROM alpine:3.22\n"), ("web/extra.conf", "x=1\n")] {
        put_file(&app, &session, &service, path, text).await.assert_redirect();
    }
    let listed = files(&app, &session, &service).await;
    assert_eq!(listed["builds"], true);
    assert_eq!(
        listed["files"],
        json!([
            row("compose.yaml", false, false, false),
            row("web/Dockerfile", true, false, false),
            row("web/extra.conf", true, false, true),
        ])
    );
    let shown: Value = app
        .get(format!("/services/{}/files/web/Dockerfile", service.uuid))
        .with_cookies_from(&session)
        .await
        .json();
    assert_eq!(shown["content"], "FROM alpine:3.22\n");
    assert_eq!(shown["repository"], "FROM alpine:3.21\n");

    blog.commit(&[("web/Dockerfile", "FROM alpine:3.23\n")]);
    let deployment = deploy(&app, &service).await?;
    // The stand-in for Podman has no volume to build from, so the build itself is left to
    // `build_podman.rs`...
    assert!(
        log(&deployment).contains("▸ Use your version of web/Dockerfile\n! The repository's web/Dockerfile changed")
    );
    assert!(log(&deployment).contains("▸ Use your version of web/extra.conf\n▸ Copy it"));

    put_file(&app, &session, &service, "web/Dockerfile", "FROM alpine:3.23\n").await;
    assert_eq!(
        overrides(&service).await?.len(),
        1,
        "the same as the repository's is no override"
    );
    app.delete(format!("/services/{}/files/web/extra.conf", service.uuid))
        .with_cookies_from(&session)
        .await
        .assert_redirect();
    assert!(overrides(&service).await?.is_empty());

    for path in ["web/%2e%2e/%2e%2e/x", "a%20b"] {
        put_file(&app, &session, &service, path, "x").await;
    }
    put_file(&app, &session, &service, "big.txt", &"x".repeat(200_001))
        .await
        .assert_redirect_back_with_errors(&["content"]);
    assert!(overrides(&service).await?.is_empty());

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn a_path_no_build_could_use_is_refused_at_once(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let blog = Blog::new(
        &app,
        &[("compose.yaml", BUILT), ("web/Dockerfile", "FROM alpine:3.21\n")],
    );
    std::os::unix::fs::symlink("web", blog.0.join("link"))?;
    blog.commit(&[]);
    let service = connected(&app, &session).await?;

    for path in ["web", "web/Dockerfile/x", "link", "link/x"] {
        put_file(&app, &session, &service, path, "x")
            .await
            .assert_redirect_back_with_errors(&["path"]);
    }
    assert!(overrides(&service).await?.is_empty());

    put_file(&app, &session, &service, "conf/a", "x").await;
    for path in ["conf", "conf/a/b"] {
        put_file(&app, &session, &service, path, "x")
            .await
            .assert_redirect_back_with_errors(&["path"]);
    }
    put_file(&app, &session, &service, "conf/b", "x").await;
    assert_eq!(overrides(&service).await?.len(), 2);

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn the_page_tells_of_every_file_that_changed_in_the_repository(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let blog = Blog::new(
        &app,
        &[("compose.yaml", BUILT), ("web/Dockerfile", "FROM alpine:3.21\n")],
    );
    let service = connected(&app, &session).await?;
    let row = |changed: bool, gone: bool| json!([{ "path": "web/Dockerfile", "changed": changed, "gone": gone }]);
    put_file(&app, &session, &service, "web/Dockerfile", "FROM alpine:3.22\n").await;
    assert_eq!(told(&app, &session, &service).await, row(false, false));

    // By a deploy...
    blog.commit(&[("web/Dockerfile", "FROM alpine:3.23\n")]);
    deploy(&app, &service).await?;
    assert_eq!(told(&app, &session, &service).await, row(true, false));

    // ...until somebody saves with the new one on screen...
    let opened = open_file(&app, &session, &service, "web/Dockerfile").await;
    put_opened(
        &app,
        &session,
        &service,
        "web/Dockerfile",
        &opened,
        "FROM alpine:3.23-mine\n",
    )
    .await;
    assert_eq!(told(&app, &session, &service).await, row(false, false));

    // ...and by saving the source again.
    std::fs::remove_file(blog.0.join("web/Dockerfile"))?;
    blog.commit(&[("web/other", "x")]);
    connect(
        &app,
        &session,
        &service,
        &[("git_url", URL), ("compose_path", "compose.yaml")],
    )
    .await
    .assert_redirect_back_without_errors();
    assert_eq!(told(&app, &session, &service).await, row(true, true));

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn an_edit_is_held_against_the_version_that_was_open(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let blog = Blog::new(
        &app,
        &[("compose.yaml", BUILT), ("web/Dockerfile", "FROM alpine:3.21\n")],
    );
    let service = connected(&app, &session).await?;
    let paths = ["compose.yaml", "web/Dockerfile"];
    let mut opened = Vec::new();
    for path in paths {
        opened.push(open_file(&app, &session, &service, path).await);
    }

    blog.commit(&[
        ("compose.yaml", &format!("{BUILT}    restart: always\n")),
        ("web/Dockerfile", "FROM alpine:3.23\n"),
    ]);
    deploy(&app, &service).await?;
    for (path, opened) in paths.iter().zip(&opened) {
        let mine = format!("{}# mine\n", opened["content"].as_str().unwrap());
        put_opened(&app, &session, &service, path, opened, &mine).await;
    }

    assert_eq!(
        told(&app, &session, &service).await,
        json!([
            { "path": "compose.yaml", "changed": true, "gone": false },
            { "path": "web/Dockerfile", "changed": true, "gone": false },
        ])
    );

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn an_edit_of_the_hub_keeps_an_outdated_compose_file_marked(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let blog = Blog::new(&app, &[("compose.yaml", COMPOSE)]);
    let mut service = connected(&app, &session).await?;
    let changed = async || told(&app, &session, &service).await[0]["changed"].clone();

    git::save_compose(&mut service.clone(), MINE, Opened::Nothing).await?;
    assert_eq!(changed().await, false, "made from the one the hub has");
    blog.commit(&[("compose.yaml", NEWER)]);
    deploy(&app, &service).await?;
    assert_eq!(changed().await, true);

    service.refresh().await?;
    git::save_compose(&mut service, &MINE.replace("1.28", "1.28.1"), Opened::Nothing).await?;
    assert_eq!(told(&app, &session, &service).await[0]["changed"], true);

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn a_compose_file_of_its_own_outlives_the_one_in_the_repository(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let blog = Blog::new(&app, &[("compose.yaml", COMPOSE)]);
    let service = connected(&app, &session).await?;
    put_file(&app, &session, &service, "compose.yaml", MINE).await;
    blog.git(&["mv", "compose.yaml", "compose.prod.yaml"]);
    blog.commit(&[]);

    let deployment = deploy(&app, &service).await?;
    assert_eq!(deployment.status, "succeeded", "{}", log(&deployment));
    assert!(log(&deployment).contains("! The repository no longer has compose.yaml\n"));
    assert_eq!(
        told(&app, &session, &service).await,
        json!([{ "path": "compose.yaml", "changed": true, "gone": true }])
    );
    let again = [("git_url", URL), ("compose_path", "compose.yaml")];
    connect(&app, &session, &service, &again)
        .await
        .assert_redirect_back_without_errors();
    assert_eq!(Service::find_or_fail(service.id).await?.compose, MINE);

    app.delete(format!("/services/{}/files/compose.yaml", service.uuid))
        .with_cookies_from(&session)
        .await
        .assert_redirect();
    assert_eq!(deploy(&app, &service).await?.status, "failed");

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn another_service_never_sees_the_files_of_one(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    Blog::new(&app, &[("compose.yaml", COMPOSE)]);
    let first = connected(&app, &session).await?;
    let project = create!(Project { name: "Other" }).await?;
    let second = create!(Service {
        project: &project,
        name: "Second",
        app_name: "second-abc123",
        compose: COMPOSE,
    })
    .await?;
    put_file(&app, &session, &first, "notes.txt", "mine").await;
    connect(
        &app,
        &session,
        &second,
        &[("git_url", URL), ("compose_path", "compose.yaml")],
    )
    .await;

    assert_eq!(
        files(&app, &session, &second).await["files"].as_array().unwrap().len(),
        1
    );

    // By hand again, there is no repository to list.
    app.delete(format!("/services/{}/git-source", first.uuid))
        .with_cookies_from(&session)
        .await
        .assert_redirect();
    app.get(format!("/services/{}/files", first.uuid))
        .with_cookies_from(&session)
        .await
        .assert_not_found();
    assert!(overrides(&first).await?.is_empty());

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn a_file_is_read_at_an_older_commit(app: Application) -> laravel::Result<()> {
    let blog = Blog::new(&app, &[("compose.yaml", COMPOSE), ("icon.png", "one")]);
    let first = blog.git(&["rev-parse", "HEAD"]);
    blog.commit(&[("icon.png", "two")]);
    let source = git::Source::new(git::Origin::Url(URL.into()), "main", "compose.yaml").unwrap();
    let hub = app.config().section::<Hub>().clone();
    let reader = Reader::new(&hub, &source.origin).await.unwrap();

    let read = async |path: &str| reader.file(&source, &first, path).await.unwrap();
    assert_eq!(read("icon.png").await.as_deref(), Some(b"one".as_slice()));
    assert_eq!(read("nope.png").await, None);

    assert!(Path::new(&hub.data_dir()).join("builds").read_dir()?.next().is_none());

    Ok(())
}

#[laravel::test]
async fn a_repository_is_the_same_by_any_way_to_it(_app: Application) -> laravel::Result<()> {
    let account = async |name: &str, base_url: &str| {
        let provider = create!(GitProvider {
            name,
            kind: "forgejo",
            base_url,
            account: "egor",
            token: "token",
        })
        .await?;
        Ok::<_, laravel::Error>(git::Origin::Account {
            provider_id: Some(provider.id),
            repository: "me/blog".into(),
        })
    };
    let (mine, other) = (
        account("Mine", "https://git.example.test").await?,
        account("Other", "https://Git.example.test/").await?,
    );
    let elsewhere = account("Elsewhere", "https://git.other.test").await?;
    let link = |url: &str| git::Origin::Url(url.into());
    for (one, two, same) in [
        (&link(URL), &mine, true),
        (&mine, &other, true),
        (&link("https://git.example.test/me/blog.git"), &link(URL), true),
        (&mine, &elsewhere, false),
        (&mine, &link("https://git.example.test/me/blog2"), false),
    ] {
        assert_eq!(git::is_same_repository(one, two).await?, same, "{one} {two}");
    }
    let gone = git::Origin::Account {
        provider_id: None,
        repository: "me/blog".into(),
    };
    assert!(!git::is_same_repository(&gone, &mine).await?);

    Ok(())
}

/// Whoever pushes to the repository before knows the secret it had.
#[laravel::test(app = with_fake_podman)]
async fn another_repository_gets_a_webhook_of_its_own(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    Blog::new(&app, &[("compose.yaml", COMPOSE), ("other.yaml", COMPOSE)]);
    let service = connected(&app, &session).await?;
    let secret = async || {
        let service = Service::find_or_fail(service.id).await?;
        Ok::<_, laravel::Error>(service.webhook_secret.as_deref().cloned().unwrap())
    };
    let before = secret().await?;
    connect(
        &app,
        &session,
        &service,
        &[("git_url", URL), ("compose_path", "other.yaml")],
    )
    .await
    .assert_redirect_back_without_errors();
    assert_eq!(secret().await?, before);
    let dotted = repositories(&app).join("me/blog.git");
    std::os::unix::fs::symlink(repositories(&app).join("me/blog"), dotted).unwrap();
    connect(
        &app,
        &session,
        &service,
        &[
            ("git_url", "https://git.example.test/me/blog.git"),
            ("compose_path", "compose.yaml"),
        ],
    )
    .await
    .assert_redirect_back_without_errors();
    assert_eq!(secret().await?, before, "the same one, by another address");

    let moved = repositories(&app).join("me/blog2");
    std::fs::rename(repositories(&app).join("me/blog"), moved).unwrap();
    connect(
        &app,
        &session,
        &service,
        &[
            ("git_url", "https://git.example.test/me/blog2"),
            ("compose_path", "compose.yaml"),
        ],
    )
    .await
    .assert_redirect_back_without_errors();
    let body = r#"{"ref":"refs/heads/main"}"#;
    let signed = |secret: &str| {
        use hmac::{Hmac, KeyInit, Mac};
        let mut mac = Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes()).unwrap();
        mac.update(body.as_bytes());
        format!("sha256={}", hex::encode(mac.finalize().into_bytes()))
    };
    for (secret, status) in [(before, 404), (secret().await?, 200)] {
        app.post(format!("/api/git/webhooks/{}", service.uuid))
            .header("content-type", "application/json")
            .header("x-github-event", "ping")
            .header("x-hub-signature-256", signed(&secret))
            .body(body)
            .await
            .assert_status(status);
    }

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn a_text_that_was_not_sent_changes_no_file(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    Blog::new(&app, &[("compose.yaml", BUILT), ("web/x.conf", "x=1\n")]);
    let service = connected(&app, &session).await?;

    app.put(format!("/services/{}/files/web/x.conf", service.uuid))
        .with_cookies_from(&session)
        .form([("opened", "")])
        .await
        .assert_invalid(&["content"]);
    assert!(overrides(&service).await?.is_empty());
    put_file(&app, &session, &service, "web/x.conf", "")
        .await
        .assert_redirect_back_without_errors();
    assert_eq!(overrides(&service).await?[0].content.as_str(), "");

    // Only the end differs, and that is an edit too.
    put_file(&app, &session, &service, "web/x.conf", "x=1\n\n").await;
    assert_eq!(overrides(&service).await?[0].content.as_str(), "x=1\n\n");

    Ok(())
}

#[laravel::test(app = with_fake_podman)]
async fn the_compose_file_has_room_beside_fifty_others(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    Blog::new(&app, &[("compose.yaml", COMPOSE)]);
    let service = connected(&app, &session).await?;
    let own = async |path: String| {
        create!(ServiceFile {
            service_id: service.id,
            path,
            content: "x",
        })
        .await
    };
    for number in 0..50 {
        own(format!("conf/{number}")).await?;
    }

    put_file(&app, &session, &service, "conf/50", "x")
        .await
        .assert_redirect_back_with_errors(&["content"]);
    put_file(&app, &session, &service, "compose.yaml", MINE)
        .await
        .assert_redirect_back_without_errors();
    assert_eq!(overrides(&service).await?.len(), 51);

    // It takes the place of none of them either.
    put_file(&app, &session, &service, "conf/50", "x")
        .await
        .assert_redirect_back_with_errors(&["content"]);
    app.delete(format!("/services/{}/files/conf/0", service.uuid))
        .with_cookies_from(&session)
        .await
        .assert_redirect();
    put_file(&app, &session, &service, "conf/50", "x")
        .await
        .assert_redirect_back_without_errors();
    assert_eq!(overrides(&service).await?.len(), 51);

    Ok(())
}

async fn told_apart_by_case() -> laravel::Result<()> {
    let service = service().await?;
    for (path, text) in [("web/Dockerfile", "one"), ("web/dockerfile", "two")] {
        assert!(git::save_file(&service, path, text, None, Opened::Nothing).await?);
    }
    git::restore_file(&service, "web/dockerfile").await?;

    let left = overrides(&service).await?;
    let left: Vec<(&str, &str)> = left
        .iter()
        .map(|file| (file.path.as_str(), file.content.as_str()))
        .collect();
    assert_eq!(left, [("web/Dockerfile", "one")]);

    Ok(())
}

#[laravel::test]
async fn paths_that_differ_only_in_case_are_two_files(_app: Application) -> laravel::Result<()> {
    told_apart_by_case().await
}

fn app_on_mariadb() -> Application {
    let url = std::env::var("RIZZY_TEST_MARIADB").expect("RIZZY_TEST_MARIADB is mariadb://user:password@host:port/db");

    app::testing::without_refresh()
        .with_envs([("DB_CONNECTION", "mariadb"), ("DATABASE_URL", &url)])
        .create()
}

/// Needs an empty database: `RIZZY_TEST_MARIADB=mariadb://… cargo test --test git_sources -- --ignored`.
#[laravel::test(app = app_on_mariadb)]
#[ignore = "needs a MariaDB"]
async fn paths_that_differ_only_in_case_are_two_files_on_mariadb(app: Application) -> laravel::Result<()> {
    app.command("migrate --force").await.assert_successful();

    told_apart_by_case().await
}
