use app::config::hub::Hub;
use app::models::{Deployment, GitProvider, Project, Service, User};
use app::support::deploys::{self, Action};
use app::support::git::overrides;
use app::testing::podman_calls;
use hmac::{Hmac, KeyInit, Mac};
use laravel::http::client::{self, Request};
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use sha2::Sha256;

const FIRST: &str = "1111111111111111111111111111111111111111";
const SECOND: &str = "2222222222222222222222222222222222222222";
const COMPOSE: &str = "services:\n  web:\n    image: docker.io/library/nginx:1.27\n";
const BUILT: &str = "services:\n  web:\n    build: .\n";
const NEWER: &str = "services:\n  web:\n    image: docker.io/library/nginx:1.28\n";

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

fn hub(app: &Application) -> Hub {
    app.config().section::<Hub>().clone()
}

async fn forgejo() -> laravel::Result<GitProvider> {
    create!(GitProvider {
        name: "Home",
        kind: "forgejo",
        base_url: "https://git.home.test",
        account: "egor",
        token: "fj-token",
    })
    .await
}

/// Answers like a Forgejo holding egor/blog, whose main branch is at `commit` with `compose`.
fn fake_forgejo(commit: &'static str, compose: &'static str) -> client::HttpFake {
    client::fake()
        .prevent_stray_requests()
        .with(
            "git.home.test/api/v1/user/repos*",
            json!([
                { "full_name": "egor/blog", "default_branch": "main", "private": true }
            ]),
        )
        .with("git.home.test/api/v1/user", json!({ "login": "egor" }))
        .with(
            "git.home.test/api/v1/repos/egor/blog/commits*",
            move |request: &Request| {
                if request.url().contains("sha=main") {
                    client::response().json(json!([{ "sha": commit }]))
                } else {
                    client::response()
                        .status(404)
                        .json(json!({ "message": "branch not found" }))
                }
            },
        )
        .with("git.home.test/api/v1/repos/egor/blog/raw/compose.yaml*", compose)
        .with("git.home.test/*", 404)
}

async fn git_service(provider: &GitProvider) -> laravel::Result<Service> {
    let project = create!(Project { name: "Lab" }).await?;
    let mut service = create!(Service {
        project: &project,
        server_id: None,
        name: "Blog",
        app_name: "blog-abc123",
        compose: COMPOSE,
    })
    .await?;
    update!(service {
        git_provider_id: Some(provider.id),
        repository: Some("egor/blog".to_owned()),
        branch: Some("main".to_owned()),
        compose_path: Some("compose.yaml".to_owned()),
        commit: Some(FIRST.to_owned()),
        repository_compose: Some(COMPOSE.to_owned()),
        webhook_secret: Some("hook-secret".to_owned()),
    })
    .await?;

    Ok(service)
}

/// One that was just created: where its Compose file comes from is still open.
async fn blank_service() -> laravel::Result<Service> {
    let project = create!(Project { name: "Lab" }).await?;
    create!(Service {
        project: &project,
        name: "Blog",
        app_name: "blog-abc123",
        compose: "",
    })
    .await
}

fn sign(secret: &str, body: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).unwrap();
    mac.update(body.as_bytes());
    format!("sha256={}", hex::encode(mac.finalize().into_bytes()))
}

fn push(branch: &str) -> String {
    json!({ "ref": format!("refs/heads/{branch}"), "after": SECOND }).to_string()
}

#[laravel::test]
async fn a_forgejo_account_is_saved_only_once_its_token_answers(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let _fake = fake_forgejo(FIRST, COMPOSE);

    app.post("/git")
        .with_cookies_from(&session)
        .from("/git")
        .form([
            ("name", "Home"),
            ("kind", "forgejo"),
            ("base_url", "https://git.home.test/"),
            ("token", "fj-token"),
        ])
        .await
        .assert_redirect_to("/git");

    let provider = GitProvider::query().first().await?.expect("provider saved");
    assert_eq!(provider.account, "egor");
    assert_eq!(provider.base_url, "https://git.home.test");
    app.assert_database_missing("git_providers", json!({ "token": "fj-token" }))
        .await;

    app.get("/git").with_cookies_from(&session).await.assert_ok();
    app.get(format!("/git/{}/repositories", provider.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_json_path("repositories.0.full_name", "egor/blog");

    Ok(())
}

#[laravel::test]
async fn a_github_repository_is_read_at_the_branch_head(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let service = blank_service().await?;
    let fake = client::fake()
        .prevent_stray_requests()
        .with("api.github.com/user", json!({ "login": "lyuksovannyy" }))
        .with(
            "api.github.com/repos/egor/blog/commits?sha=main*",
            json!([{ "sha": FIRST }]),
        )
        .with(
            "api.github.com/repos/egor/blog/contents/deploy/compose.yaml?ref=1111*",
            COMPOSE,
        );

    app.post("/git")
        .with_cookies_from(&session)
        .from("/git")
        .form([("name", "GitHub"), ("kind", "github"), ("token", "github_pat_x")])
        .await
        .assert_redirect_to("/git");
    let provider = GitProvider::query().first().await?.expect("provider saved");
    assert_eq!(provider.base_url, "https://github.com");

    app.put(format!("/services/{}/git-source", service.uuid))
        .with_cookies_from(&session)
        .form([
            ("git_provider", provider.uuid.to_string().as_str()),
            ("repository", "https://github.com/egor/blog"),
            ("branch", "main"),
            ("compose_path", "deploy/compose.yaml"),
        ])
        .await
        .assert_redirect();

    let service = Service::find_or_fail(service.id).await?;
    assert_eq!(service.compose, COMPOSE);
    fake.assert_sent(|request: &Request| {
        request.url().contains("/contents/") && request.header("accept") == Some("application/vnd.github.raw+json")
    });

    Ok(())
}

#[laravel::test]
async fn a_refused_token_is_not_saved(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let _fake = client::fake().with(
        "git.home.test/*",
        client::response().status(401).json(json!({ "message": "bad token" })),
    );

    app.post("/git")
        .with_cookies_from(&session)
        .from("/git")
        .form([
            ("name", "Home"),
            ("kind", "forgejo"),
            ("base_url", "https://git.home.test"),
            ("token", "nope"),
        ])
        .await
        .assert_redirect_back_with_errors(&["token"]);

    assert!(GitProvider::query().first().await?.is_none());

    Ok(())
}

#[laravel::test]
async fn a_service_can_take_its_compose_file_from_a_repository(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let provider = forgejo().await?;
    let service = blank_service().await?;
    let _fake = fake_forgejo(FIRST, COMPOSE);

    app.put(format!("/services/{}/git-source", service.uuid))
        .with_cookies_from(&session)
        .form([
            ("git_provider", provider.uuid.to_string().as_str()),
            ("repository", "egor/blog"),
            ("branch", "main"),
            ("compose_path", "compose.yaml"),
        ])
        .await
        .assert_redirect();

    let service = Service::find_or_fail(service.id).await?;
    assert_eq!(service.compose, COMPOSE);
    assert_eq!(service.commit.as_deref(), Some(FIRST));
    assert_eq!(service.git_provider_id, Some(provider.id));
    assert_eq!(service.webhook_secret.as_deref().map(String::len), Some(48));

    app.get(format!("/services/{}", service.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok();

    Ok(())
}

#[laravel::test]
async fn a_new_service_takes_its_variables_before_the_repository_that_needs_them(
    app: Application,
) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let provider = forgejo().await?;
    let service = blank_service().await?;
    let path = format!("/services/{}", service.uuid);
    let _fake = fake_forgejo(
        FIRST,
        "services:\n  web:\n    image: docker.io/library/nginx:1.27\n    environment:\n      SECRET: ${APP_SECRET:?set APP_SECRET}\n",
    );
    let connect = || {
        app.put(format!("{path}/git-source"))
            .with_cookies_from(&session)
            .from(&path)
            .form([
                ("git_provider", provider.uuid.to_string()),
                ("repository", "egor/blog".to_owned()),
                ("branch", "main".to_owned()),
                ("compose_path", "compose.yaml".to_owned()),
            ])
    };

    app.put(&path)
        .with_cookies_from(&session)
        .from(&path)
        .form([("compose", ""), ("env", "APP_SECRET=1")])
        .await
        .assert_redirect_to(&path);
    app.get(&path)
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .flash("toast", "Saved. Add a Compose file or a repository to deploy it.");
    let saved = Service::find_or_fail(service.id).await?;
    assert!(saved.is_blank());
    assert_eq!(saved.variables().get("APP_SECRET").map(String::as_str), Some("1"));

    connect().await.assert_redirect_to(&path);
    let connected = Service::find_or_fail(service.id).await?;
    assert!(connected.compose.contains("APP_SECRET"));
    assert_eq!(connected.variables().get("APP_SECRET").map(String::as_str), Some("1"));

    Ok(())
}

#[laravel::test]
async fn a_missing_branch_or_file_is_refused_on_the_form(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let provider = forgejo().await?;
    let service = blank_service().await?;
    let path = format!("/services/{}", service.uuid);
    let _fake = fake_forgejo(FIRST, COMPOSE);

    for (branch, file, field) in [
        ("dev", "compose.yaml", "branch"),
        ("main", "docker-compose.yml", "compose_path"),
        ("main", "../x", "compose_path"),
    ] {
        app.put(format!("{path}/git-source"))
            .with_cookies_from(&session)
            .from(&path)
            .form([
                ("git_provider", provider.uuid.to_string().as_str()),
                ("repository", "egor/blog"),
                ("branch", branch),
                ("compose_path", file),
            ])
            .await
            .assert_redirect_back_with_errors(&[field]);
    }

    assert!(Service::find_or_fail(service.id).await?.is_blank());

    Ok(())
}

#[laravel::test]
async fn a_repository_compose_file_the_deploy_would_refuse_is_connected_to_be_changed(
    app: Application,
) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let provider = forgejo().await?;
    let service = blank_service().await?;
    let path = format!("/services/{}", service.uuid);
    let connect = || {
        app.put(format!("{path}/git-source"))
            .with_cookies_from(&session)
            .from(&path)
            .form([
                ("git_provider", provider.uuid.to_string().as_str()),
                ("repository", "egor/blog"),
                ("branch", "main"),
                ("compose_path", "compose.yaml"),
            ])
    };
    let theirs = "services:\n  web:\n    image: docker.io/library/nginx:1.27\n    volumes: ['./conf:/etc/nginx']\n";
    {
        let _fake = fake_forgejo(FIRST, "name: not a Compose file\n");
        connect().await.assert_redirect_back_with_errors(&["compose_path"]);
        assert!(Service::find_or_fail(service.id).await?.source().is_none());
    }

    let _fake = fake_forgejo(FIRST, theirs);
    connect().await.assert_redirect_back_without_errors();
    let page = app.get(&path).with_cookies_from(&session).await;
    let said = page.assert_inertia().page().flash["error"].to_string();
    assert!(
        said.contains("Connected, but compose.yaml")
            && said.contains("Line 4: web mounts `./conf` from beside the file"),
        "{said}"
    );
    let connected = Service::find_or_fail(service.id).await?;
    assert_eq!(connected.repository_compose.as_deref(), Some(theirs));

    // What was typed beside it is kept, and a version of one's own puts it right.
    let mine = theirs.replace("./conf", "conf");
    for form in [vec![("env", "A=1")], vec![("compose", mine.as_str()), ("env", "A=1")]] {
        app.put(&path)
            .with_cookies_from(&session)
            .from(&path)
            .form(form)
            .await
            .assert_redirect_back_without_errors();
    }
    let changed = Service::find_or_fail(service.id).await?;
    assert_eq!(
        (changed.compose.as_str(), changed.repository_compose.as_deref()),
        (mine.as_str(), Some(theirs))
    );
    assert_eq!(changed.variables().get("A").map(String::as_str), Some("1"));

    Ok(())
}

#[laravel::test]
async fn a_repository_compose_file_may_build_its_images(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let provider = forgejo().await?;
    let service = blank_service().await?;
    let path = format!("/services/{}", service.uuid);
    let _fake = fake_forgejo(FIRST, BUILT);

    app.put(format!("{path}/git-source"))
        .with_cookies_from(&session)
        .from(&path)
        .form([
            ("git_provider", provider.uuid.to_string().as_str()),
            ("repository", "egor/blog"),
            ("branch", "main"),
            ("compose_path", "compose.yaml"),
        ])
        .await
        .assert_redirect();

    let service = Service::find_or_fail(service.id).await?;
    assert_eq!(service.compose, BUILT);

    app.put(format!("/services/{}", service.uuid))
        .with_cookies_from(&session)
        .from(&format!("/services/{}", service.uuid))
        .form([("env", "A=1")])
        .await
        .assert_redirect();

    let service = Service::find_or_fail(service.id).await?;
    assert_eq!(service.env.as_deref().map(String::as_str), Some("A=1"));

    Ok(())
}

#[laravel::test]
async fn the_repository_is_downloaded_at_the_deployed_commit(_app: Application) -> laravel::Result<()> {
    let provider = forgejo().await?;
    let fake = client::fake().prevent_stray_requests().with(
        format!("git.home.test/api/v1/repos/egor/blog/archive/{FIRST}.tar.gz").as_str(),
        "tarball bytes",
    );
    let path = std::env::temp_dir().join(format!("rizzy-archive-{}", hub_ops::hex(6)));

    let size = provider.api().archive("egor/blog", FIRST, &path).await.unwrap();

    assert_eq!(size, 13);
    assert_eq!(std::fs::read(&path)?, b"tarball bytes");
    fake.assert_sent(|request: &Request| request.header("authorization").is_some());
    assert!(
        provider
            .api()
            .archive("egor/blog", "main; rm -rf /", &path)
            .await
            .is_err()
    );
    std::fs::remove_file(path)?;

    Ok(())
}

#[laravel::test]
async fn an_edited_compose_file_overrides_the_repositorys(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let provider = forgejo().await?;
    let service = git_service(&provider).await?;

    app.put(format!("/services/{}", service.uuid))
        .with_cookies_from(&session)
        .from(&format!("/services/{}", service.uuid))
        .form([("compose", NEWER), ("env", "A=1")])
        .await
        .assert_redirect();

    let service = Service::find_or_fail(service.id).await?;
    assert_eq!(service.compose, NEWER);
    assert_eq!(service.repository_compose.as_deref(), Some(COMPOSE));
    assert_eq!(service.variables().get("A").map(String::as_str), Some("1"));
    let own = overrides(&service).await?;
    assert_eq!(own.len(), 1);
    assert_eq!(own[0].path, "compose.yaml");
    app.assert_database_missing("service_files", json!({ "content": NEWER }))
        .await;

    app.delete(format!("/services/{}/git-source", service.uuid))
        .with_cookies_from(&session)
        .from(&format!("/services/{}", service.uuid))
        .await
        .assert_redirect();

    let service = Service::find_or_fail(service.id).await?;
    assert!(service.source().is_none());
    assert!(service.webhook_secret.is_none());
    assert_eq!(service.compose, NEWER, "the text in force is the one that goes on");
    assert!(overrides(&service).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_provider_in_use_cannot_be_disconnected(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let provider = forgejo().await?;
    git_service(&provider).await?;

    app.delete(format!("/git/{}", provider.uuid))
        .with_cookies_from(&session)
        .from("/git")
        .await
        .assert_redirect();

    assert!(GitProvider::find(provider.id).await?.is_some());

    Ok(())
}

#[laravel::test(app = app::testing::with_fake_podman)]
async fn a_signed_push_to_the_branch_redeploys_from_the_new_commit(app: Application) -> laravel::Result<()> {
    let provider = forgejo().await?;
    let service = git_service(&provider).await?;
    let _fake = fake_forgejo(SECOND, NEWER);
    let body = push("main");

    app.post(format!("/api/git/webhooks/{}", service.uuid))
        .header("content-type", "application/json")
        .header("x-forgejo-event", "push")
        .header(
            "x-forgejo-signature",
            sign("hook-secret", &body).trim_start_matches("sha256="),
        )
        .body(body)
        .await
        .assert_status(202);

    let deployment = finished(service.id).await?;
    let source = deployment.git_source.expect("where the file came from").0;
    assert_eq!(source.url, format!("{}/egor/blog", provider.base_url));
    assert_eq!(source.commit.as_deref(), Some(SECOND));
    let log = deployment.log.unwrap_or_default();
    assert!(log.contains("Fetch compose.yaml from egor/blog (main)"), "{log}");
    assert!(log.contains("commit 222222222222"), "{log}");

    let service = Service::find_or_fail(service.id).await?;
    assert_eq!(service.compose, NEWER);
    assert_eq!(service.commit.as_deref(), Some(SECOND));

    let calls = podman_calls(&app);
    let made: Vec<&String> = calls.iter().filter(|call| call.starts_with("create ")).collect();
    assert_eq!(
        made,
        [concat!(
            "create --name next.blog-abc123-web --network blog-abc123 --network-alias web --restart no ",
            "--label rizzy.stack=blog-abc123 --label rizzy.service=web docker.io/library/nginx:1.28"
        )],
        "{calls:?}"
    );

    Ok(())
}

#[laravel::test(app = app::testing::with_fake_podman)]
async fn pushes_during_a_deploy_wait_and_deploy_once_it_ends(app: Application) -> laravel::Result<()> {
    let provider = forgejo().await?;
    let service = git_service(&provider).await?;
    let _fake = fake_forgejo(SECOND, NEWER);
    let body = push("main");
    let pushed = || {
        app.post(format!("/api/git/webhooks/{}", service.uuid))
            .header("content-type", "application/json")
            .header("x-forgejo-event", "push")
            .header(
                "x-forgejo-signature",
                sign("hook-secret", &body).trim_start_matches("sha256="),
            )
            .body(body.clone())
    };
    let stop = create!(Deployment {
        service: &service,
        action: "stop",
        status: "queued",
        runner: deploys::runner(),
    })
    .await?;

    pushed().await.assert_status(202).assert_json_path("waiting", true);
    pushed().await.assert_status(202).assert_json_path("waiting", true);

    let waiting = Deployment::query()
        .filter(Deployment::status.eq("waiting"))
        .get()
        .await?;
    assert_eq!(waiting.len(), 1, "two pushes share one waiting deploy");
    assert_eq!(Service::find_or_fail(service.id).await?.commit.as_deref(), Some(FIRST));

    laravel::task::background(deploys::running(stop.id, Action::Stop, hub(&app)))?;

    for _ in 0..100 {
        let deployment = Deployment::find_or_fail(waiting[0].id).await?;
        if deployment.finished_at.is_some() {
            let log = deployment.log.unwrap_or_default();
            assert!(log.contains("commit 222222222222"), "{log}");
            assert_eq!(Service::find_or_fail(service.id).await?.commit.as_deref(), Some(SECOND));
            return Ok(());
        }
        laravel::task::sleep(std::time::Duration::from_millis(50)).await;
    }

    panic!("the waiting deploy never ran");
}

#[laravel::test]
async fn unsigned_or_unrelated_pushes_deploy_nothing(app: Application) -> laravel::Result<()> {
    let provider = forgejo().await?;
    let service = git_service(&provider).await?;
    let url = format!("/api/git/webhooks/{}", service.uuid);
    let body = push("main");

    app.post(&url)
        .header("x-github-event", "push")
        .header("x-hub-signature-256", sign("wrong-secret", &body))
        .body(body.clone())
        .await
        .assert_not_found();

    app.post(&url)
        .header("x-github-event", "push")
        .body(body.clone())
        .await
        .assert_not_found();

    let other = push("dev");
    app.post(&url)
        .header("x-github-event", "push")
        .header("x-hub-signature-256", sign("hook-secret", &other))
        .body(other)
        .await
        .assert_ok();

    let ping = json!({ "zen": "hi" }).to_string();
    app.post(&url)
        .header("x-github-event", "ping")
        .header("x-hub-signature-256", sign("hook-secret", &ping))
        .body(ping)
        .await
        .assert_ok();

    assert!(Deployment::query().first().await?.is_none());

    Ok(())
}

/// The deploy runs in the background; there is no Podman here, so it fails after the fetch.
async fn finished(service_id: u64) -> laravel::Result<Deployment> {
    for _ in 0..100 {
        let deployment = Deployment::query()
            .filter(Deployment::service_id.eq(service_id))
            .first()
            .await?
            .expect("deployment recorded");
        if deployment.finished_at.is_some() {
            return Ok(deployment);
        }
        laravel::task::sleep(std::time::Duration::from_millis(50)).await;
    }

    panic!("the deploy never finished");
}

#[laravel::test]
async fn the_picker_lists_repositories_past_the_first_page(app: Application) -> laravel::Result<()> {
    let _http =
        client::fake()
            .prevent_stray_requests()
            .with("git.home.test/api/v1/user/repos*", |request: &Request| {
                let (name, link) = if request.url().contains("page=2") {
                    ("team/wiki", "")
                } else {
                    (
                        "egor/blog",
                        "<https://git.home.test/api/v1/user/repos?page=2>; rel=\"next\"",
                    )
                };
                client::response()
                    .header("Link", link)
                    .json(json!([{ "full_name": name, "default_branch": "main", "private": true }]))
            });
    let session = unlocked(&app).await?;
    let provider = forgejo().await?;

    app.get(format!("/git/{}/repositories", provider.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_json(json!({
            "repositories": [
                { "full_name": "egor/blog", "default_branch": "main", "private": true },
                { "full_name": "team/wiki", "default_branch": "main", "private": true },
            ],
            "more": false,
            "error": null,
        }));

    Ok(())
}
