use std::sync::atomic::{AtomicUsize, Ordering};

use app::models::{Project, Proxy, Server, Service, ServiceDomain, User};
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

static APPS: AtomicUsize = AtomicUsize::new(0);

/// Each test gets its own key folder, since server IDs repeat across test databases...
fn app() -> Application {
    let dir = std::env::temp_dir().join(format!(
        "rizzy-hub-test-{}-{}",
        std::process::id(),
        APPS.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);

    app::testing::configure()
        .with_env("HUB_DATA_DIR", dir.to_string_lossy().into_owned())
        .create()
}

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

async fn add(app: &Application, session: &TestResponse, name: &str, host: &str) -> laravel::Result<Server> {
    app.post("/servers")
        .with_cookies_from(session)
        .form([("name", name), ("host", host), ("username", "podman")])
        .await
        .assert_redirect();

    Server::query().filter(Server::name.eq(name)).first_or_fail().await
}

#[laravel::test(app = app)]
async fn every_new_server_gets_its_own_wireguard_address_and_key(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;

    let vps = add(&app, &session, "oracle", "203.0.113.9").await?;
    let nas = add(&app, &session, "nas", "192.168.1.20").await?;

    assert_eq!(vps.wg_address.as_deref(), Some("10.213.7.1"));
    assert_eq!(nas.wg_address.as_deref(), Some("10.213.7.2"));
    assert!(vps.wg_public_key.is_some());
    assert_ne!(vps.wg_public_key, nas.wg_public_key);
    assert!(!vps.wg_gateway);

    Ok(())
}

#[laravel::test(app = app)]
async fn there_is_only_ever_one_gateway(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let vps = add(&app, &session, "oracle", "203.0.113.9").await?;
    let home = add(&app, &session, "home", "192.168.1.10").await?;

    app.put(format!("/servers/{}/gateway", vps.uuid))
        .with_cookies_from(&session)
        .from("/servers")
        .form([("endpoint", "")])
        .await
        .assert_redirect_to("/servers");
    app.put(format!("/servers/{}/gateway", home.uuid))
        .with_cookies_from(&session)
        .from("/servers")
        .form([("endpoint", "home.example.net:51900")])
        .await
        .assert_redirect_to("/servers");

    let vps = Server::find_or_fail(vps.id).await?;
    let home = Server::find_or_fail(home.id).await?;
    assert!(!vps.wg_gateway);
    assert!(home.wg_gateway);
    assert_eq!(home.gateway_endpoint().unwrap(), "home.example.net:51900");

    Ok(())
}

#[laravel::test(app = app)]
async fn a_bad_gateway_endpoint_is_refused(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let vps = add(&app, &session, "oracle", "203.0.113.9").await?;

    app.put(format!("/servers/{}/gateway", vps.uuid))
        .with_cookies_from(&session)
        .from("/servers")
        .form([("endpoint", "-oProxyCommand=x")])
        .await
        .assert_redirect_to("/servers");

    assert!(!Server::find_or_fail(vps.id).await?.wg_gateway);

    Ok(())
}

#[laravel::test(app = app)]
async fn repointing_a_server_keeps_its_wireguard_address(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let nas = add(&app, &session, "nas", "192.168.1.20").await?;

    app.put(format!("/servers/{}", nas.uuid))
        .with_cookies_from(&session)
        .from(&format!("/servers/{}", nas.uuid))
        .form([("host", "192.168.1.42"), ("username", "podman")])
        .await
        .assert_redirect_to(format!("/servers/{}", nas.uuid));

    let moved = Server::find_or_fail(nas.id).await?;
    assert_eq!(moved.host, "192.168.1.42");
    assert_eq!(moved.status, "new");
    assert_eq!(moved.wg_address, nas.wg_address);
    assert_eq!(moved.wg_public_key, nas.wg_public_key);

    Ok(())
}

#[laravel::test(app = app)]
async fn a_servers_name_is_changed_with_its_look_and_nowhere_else(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let nas = add(&app, &session, "nas", "192.168.1.20").await?;
    let page = format!("/servers/{}", nas.uuid);

    app.put(&page)
        .with_cookies_from(&session)
        .from(&page)
        .form([("name", "other"), ("host", "192.168.1.20"), ("username", "podman")])
        .await
        .assert_redirect_to(&page);
    assert_eq!(Server::find_or_fail(nas.id).await?.name, "nas");

    app.put(format!("{page}/details"))
        .with_cookies_from(&session)
        .from(&page)
        .form([("name", "Хранилище"), ("icon", "volumes"), ("color", "violet")])
        .await
        .assert_redirect_to(&page);
    let saved = Server::find_or_fail(nas.id).await?;
    assert_eq!(saved.name, "Хранилище");
    assert_eq!(saved.icon.as_deref(), Some("volumes"));
    assert_eq!(saved.color.as_deref(), Some("violet"));
    assert_eq!((saved.host, saved.status), (nas.host, nas.status));

    app.put(format!("{page}/details"))
        .with_cookies_from(&session)
        .from(&page)
        .form([("name", ""), ("color", "red")])
        .await
        .assert_redirect_back_with_errors(&["name", "color"]);

    Ok(())
}

#[laravel::test(app = app)]
async fn connecting_without_a_gateway_explains_what_to_do(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let nas = add(&app, &session, "nas", "192.168.1.20").await?;

    app.post(format!("/servers/{}/wireguard", nas.uuid))
        .with_cookies_from(&session)
        .from(&format!("/servers/{}", nas.uuid))
        .await
        .assert_redirect_to(format!("/servers/{}", nas.uuid));

    Ok(())
}

#[laravel::test(app = app)]
async fn the_hub_machine_joins_the_network_once(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    add(&app, &session, "oracle", "203.0.113.9").await?;

    for _ in 0..2 {
        app.post("/servers/local")
            .with_cookies_from(&session)
            .form([("username", "egor")])
            .await
            .assert_redirect();
    }

    let local = Server::this_machine().await?.expect("the hub machine was added");
    assert_eq!(local.host, hub_ops::host::ssh_address());
    assert_eq!(local.username, "egor");
    assert_eq!(local.wg_address.as_deref(), Some("10.213.7.2"));
    assert!(local.wg_public_key.is_some());
    assert!(!local.public_key.is_empty());
    app.assert_database_count("servers", 2).await;

    Ok(())
}

#[laravel::test(app = app)]
async fn the_hub_machine_is_placed_as_local_and_needs_an_endpoint_to_be_the_gateway(
    app: Application,
) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    app.post("/servers/local")
        .with_cookies_from(&session)
        .form([("username", "egor")])
        .await;
    let local = Server::this_machine().await?.unwrap();
    let nas = add(&app, &session, "nas", "192.168.1.20").await?;

    assert_eq!(local.placement(), None);
    assert_eq!(nas.placement(), Some(nas.id));
    assert_eq!(
        Server::placeable().await?.iter().map(|s| s.id).collect::<Vec<_>>(),
        [nas.id]
    );

    app.put(format!("/servers/{}/gateway", local.uuid))
        .with_cookies_from(&session)
        .from(&format!("/servers/{}", local.uuid))
        .form([("endpoint", "")])
        .await
        .assert_redirect();
    assert!(!Server::find_or_fail(local.id).await?.wg_gateway);

    app.put(format!("/servers/{}/gateway", local.uuid))
        .with_cookies_from(&session)
        .from(&format!("/servers/{}", local.uuid))
        .form([("endpoint", "home.example.com")])
        .await
        .assert_redirect();
    let local = Server::find_or_fail(local.id).await?;
    assert!(local.wg_gateway);
    assert_eq!(local.gateway_endpoint().unwrap(), "home.example.com:51820");

    Ok(())
}

#[laravel::test(app = app)]
async fn pages_address_a_server_by_its_uuid_and_never_show_its_id(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let nas = add(&app, &session, "nas", "192.168.1.20").await?;

    app.get(format!("/servers/{}", nas.id))
        .with_cookies_from(&session)
        .await
        .assert_not_found();
    app.get(format!("/servers/{}", nas.uuid))
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .component("Servers/Show")
        .has("server.uuid")
        .missing("server.id");

    Ok(())
}

#[laravel::test(app = app)]
async fn the_terminal_page_knows_of_tmux_only_what_a_check_found(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let nas = add(&app, &session, "nas", "192.168.1.20").await?;
    let tmux = async || {
        app.get(format!("/servers/{}/terminal", nas.uuid))
            .with_cookies_from(&session)
            .await
            .assert_inertia()
            .component("Servers/Terminal")
            .has("server.uuid")
            .prop("tmux")
            .and_then(|found| found.as_bool())
    };

    assert_eq!(tmux().await, None);
    for (status, found) in [("ok", true), ("warn", false)] {
        let report = serde_json::json!({ "checks": [{ "key": "tmux", "status": status, "detail": "", "hint": null }] });
        let mut checked = Server::find_or_fail(nas.id).await?;
        update!(checked {
            preflight: report.to_string()
        })
        .await?;
        assert_eq!(tmux().await, Some(found));
    }

    Ok(())
}

#[laravel::test(app = app)]
async fn a_server_runs_podman_unless_docker_is_picked(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let nas = add(&app, &session, "nas", "192.168.1.20").await?;
    assert_eq!(nas.runtime, "podman");

    app.post("/servers")
        .with_cookies_from(&session)
        .form([
            ("name", "ct"),
            ("host", "192.168.1.30"),
            ("username", "rizzy"),
            ("runtime", "docker"),
        ])
        .await
        .assert_redirect();
    let ct = Server::query().filter(Server::name.eq("ct")).first_or_fail().await?;
    assert_eq!(ct.runtime_kind(), hub_ops::Runtime::Docker);

    app.post("/servers")
        .with_cookies_from(&session)
        .form([
            ("name", "x"),
            ("host", "192.168.1.31"),
            ("username", "rizzy"),
            ("runtime", "lxc"),
        ])
        .await
        .assert_invalid(&["runtime"]);

    Ok(())
}

#[laravel::test(app = app)]
async fn the_runtime_changes_only_on_an_empty_remote_server(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let mut nas = add(&app, &session, "nas", "192.168.1.20").await?;
    update!(nas {
        status: "ready",
        preflight: "{}"
    })
    .await?;
    let switch = |server: &Server, runtime: &'static str| {
        app.put(format!("/servers/{}", server.uuid))
            .with_cookies_from(&session)
            .form([
                ("host", server.host.as_str()),
                ("username", server.username.as_str()),
                ("runtime", runtime),
            ])
    };

    switch(&nas, "docker").await.assert_redirect();
    let nas = Server::find_or_fail(nas.id).await?;
    assert_eq!((nas.runtime.as_str(), nas.status.as_str()), ("docker", "new"));
    assert!(nas.preflight.is_none());

    let project = create!(Project { name: "Blog" }).await?;
    create!(Service {
        project: &project,
        server_id: Some(nas.id),
        name: "web",
        app_name: "blog-web",
        compose: "services: {web: {image: nginx}}",
    })
    .await?;
    switch(&nas, "podman").await.assert_invalid(&["runtime"]);

    app.post("/servers/local")
        .with_cookies_from(&session)
        .form([("username", "egor")])
        .await;
    let local = Server::this_machine().await?.unwrap();
    switch(&local, "docker").await.assert_invalid(&["runtime"]);

    Ok(())
}

#[laravel::test(app = app)]
async fn a_server_says_what_runs_on_it_and_stays_while_something_does(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let nas = add(&app, &session, "nas", "192.168.1.20").await?;
    let project = create!(Project { name: "Home" }).await?;
    let service = create!(Service {
        project: &project,
        server_id: Some(nas.id),
        name: "Blog",
        app_name: "blog-abc123",
        compose: "services: {}",
    })
    .await?;
    create!(Service {
        project: &project,
        name: "On the hub",
        app_name: "hub-abc123",
        compose: "services: {}",
    })
    .await?;

    app.get("/servers")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .satisfies("servers.0.hosted", |hosted: u64| hosted == 1)
        .missing("servers.0.public_key");
    app.get(format!("/servers/{}", nas.uuid))
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .satisfies("hosted.0.name", |name: String| name == "Blog")
        .satisfies("hosted.0.project.name", |name: String| name == "Home")
        .missing("hosted.1")
        .satisfies("kept", |reason: String| reason.starts_with("Services or databases"));

    let remove = || {
        app.delete(format!("/servers/{}", nas.uuid))
            .with_cookies_from(&session)
            .from("/servers?servers.group=runtime")
    };
    remove().await.assert_redirect_to("/servers?servers.group=runtime");
    assert!(Server::query().filter(Server::id.eq(nas.id)).exists().await?);

    service.delete().await?;
    remove().await.assert_redirect_to("/servers?servers.group=runtime");
    assert!(!Server::query().filter(Server::id.eq(nas.id)).exists().await?);

    Ok(())
}

#[laravel::test(app = app)]
async fn an_unreachable_server_keeps_the_reason_until_it_is_repointed(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let nas = add(&app, &session, "nas", "127.0.0.1").await?;
    let update = |port: &'static str| {
        app.put(format!("/servers/{}", nas.uuid))
            .with_cookies_from(&session)
            .from("/servers")
            .form([("host", "127.0.0.1"), ("username", "podman"), ("port", port)])
    };
    // Nothing listens there, so the answer is a refusal at once...
    update("1").await.assert_redirect_to("/servers");

    app.post(format!("/servers/{}/checks", nas.uuid))
        .with_cookies_from(&session)
        .from("/servers")
        .await
        .assert_redirect_to("/servers");

    let checked = Server::find_or_fail(nas.id).await?;
    assert_eq!(checked.status, "unreachable");
    let reason = checked.status_detail.expect("a reason is kept");
    app.get("/servers")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .satisfies("servers.0.status_detail", |shown: String| shown == reason);

    // What an earlier look found is about the old machine...
    let mut checked = Server::find_or_fail(nas.id).await?;
    update!(checked {
        preflight: "{}",
        sampled_at: laravel::now(),
        sample_error: "timed out",
        cpu_percent: 12,
        disk_used_bytes: 90,
        disk_total_bytes: 100,
    })
    .await?;
    update("1").await.assert_redirect_to("/servers");
    assert!(Server::find_or_fail(nas.id).await?.preflight.is_some());

    update("2222").await.assert_redirect_to("/servers");
    let repointed = Server::find_or_fail(nas.id).await?;
    assert_eq!(repointed.status, "new");
    assert_eq!(repointed.status_detail, None);
    assert_eq!(repointed.preflight, None);
    assert_eq!(repointed.checked_at, None);
    assert_eq!(repointed.sampled_at, None);
    assert_eq!(repointed.sample_error, None);
    assert_eq!(repointed.cpu_percent, None);
    assert_eq!(repointed.disk_total_bytes, None);

    Ok(())
}

#[laravel::test(app = app)]
async fn the_list_gives_the_reason_a_server_is_kept_for(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    app.post("/servers/local")
        .with_cookies_from(&session)
        .form([("username", "egor")])
        .await;
    let mut local = Server::this_machine().await?.unwrap();
    update!(local { name: "hub" }).await?;
    let project = create!(Project { name: "Home" }).await?;
    let service = create!(Service {
        project: &project,
        name: "Blog",
        app_name: "blog-abc123",
        compose: "services: {}",
    })
    .await?;
    let kept = async || {
        app.get("/servers")
            .with_cookies_from(&session)
            .await
            .assert_inertia()
            .prop("servers.0.kept")
            .and_then(|reason| reason.as_str().map(str::to_owned))
    };

    // The hub's machine keeps running what it runs without its row; only a route needs the row...
    assert_eq!(kept().await, None);

    let vps = create!(Server {
        name: "vps",
        host: "203.0.113.9",
        username: "podman",
        public_key: "",
    })
    .await?;
    let proxy = create!(Proxy { server: &vps }).await?;
    create!(ServiceDomain {
        service_id: Some(service.id),
        proxy: &proxy,
        hostname: "blog.example.test",
        protocol: "http",
        scope: "public",
        port: 80,
        public_port: 443,
    })
    .await?;
    assert!(
        kept()
            .await
            .unwrap()
            .starts_with("Domains route to services on this machine")
    );

    Ok(())
}

#[laravel::test(app = app)]
async fn a_refused_address_or_user_says_what_to_type(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;

    app.post("/servers")
        .with_cookies_from(&session)
        .from("/servers")
        .form([("name", "nas"), ("host", "bad host!"), ("username", "Root User")])
        .await
        .assert_invalid_messages(&[
            ("host", "Enter an IP address or a hostname, like 192.168.1.20"),
            ("username", "Enter the Linux account name, like rizzy"),
        ]);

    Ok(())
}
