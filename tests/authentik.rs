use app::config::hub::Hub;
use app::models::{
    AuthentikSetup, Deployment, Project, Proxy, Server, Service, ServiceDomain, SetupState, SsoProvider, User,
};
use app::support::deploys::{self, Action};
use app::support::{authentik, authentik_setup};
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

mod fake_authentik;

use fake_authentik::fake;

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

/// Port 1 on loopback refuses at once, so background deploys and proxy syncs fail fast.
async fn server(name: &str, wg_address: &str) -> laravel::Result<Server> {
    create!(Server {
        name,
        host: "127.0.0.1",
        port: 1,
        username: "podman",
        public_key: "",
        wg_address: Some(wg_address),
    })
    .await
}

/// An Authentik the hub's setup never ran for.
async fn handmade_authentik(project: &Project, server: &Server) -> laravel::Result<Service> {
    create!(Service {
        project: project,
        server_id: Some(server.id),
        name: "Authentik",
        app_name: "authentik-old123",
        compose: AUTHENTIK,
        env: Some("PORT=9000\nROOT_URL=https://auth.example.com/\n"),
    })
    .await
}

const AUTHENTIK: &str = "services:
  server:
    image: ghcr.io/goauthentik/server:2026.11.0
    command: server
    ports: ['${PORT}:9000']
  worker:
    image: ghcr.io/goauthentik/server:2026.11.0
    command: worker
";

/// The hub saw its web server on port 9000 of the machine.
async fn seen(authentik: &Service) -> laravel::Result<()> {
    let mut setup = AuthentikSetup::of(authentik).await?;
    update!(setup {
        outpost: Some("10.213.7.2:9000")
    })
    .await
}

async fn install(app: &Application, session: &TestResponse, key: &str, server: &Server) -> Service {
    let mut form = vec![("server", server.uuid.to_string())];
    // Authentik is only installed from the SSO page, with its admin account.
    let path = if key == "authentik" {
        form.extend([
            ("name", "Egor".to_owned()),
            ("username", "egor".to_owned()),
            ("email", "egor@example.test".to_owned()),
            ("password", "long enough one".to_owned()),
            ("password_confirmation", "long enough one".to_owned()),
        ]);
        "/sso".to_owned()
    } else {
        format!("/apps/{key}/installs")
    };
    app.post(path)
        .with_cookies_from(session)
        .form(form)
        .await
        .assert_redirect();

    Service::query()
        .order_by(Service::id.desc())
        .first()
        .await
        .unwrap()
        .expect("installed")
}

/// Installs Authentik from the SSO page and lets its first deploy, which fails at once against
/// port 1, end before calling the setup proven and the web server seen.
async fn install_ready_authentik(
    app: &Application,
    session: &TestResponse,
    server: &Server,
) -> laravel::Result<Service> {
    let authentik = install(app, session, "authentik", server).await;
    for _ in 0..50 {
        if !app::support::deploys::busy(&authentik).await? {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let mut setup = AuthentikSetup::of(&authentik).await?;
    update!(setup {
        state: SetupState::Ready,
        admin_uuid: Some("0c9d6f3e-admin"),
        admin_username: Some("egor"),
        outpost: Some("10.213.7.2:9000"),
    })
    .await?;

    Ok(authentik)
}

/// What connecting an app does to it, without the deploy that follows.
async fn link(app: &Application, client: &mut Service, authentik: &Service) -> laravel::Result<Result<(), String>> {
    let ready = authentik_setup::ready(authentik).await?.expect("ready");
    let hub = app.config().section::<Hub>().clone();

    Ok(authentik::link(&hub, client, &ready).await.map(drop))
}

#[laravel::test]
async fn grafana_installed_next_to_authentik_signs_in_through_it(app: Application) -> laravel::Result<()> {
    let _authentik_itself = fake(&app);
    let session = unlocked(&app).await?;
    let home = server("home", "10.213.7.2").await?;

    let authentik = install_ready_authentik(&app, &session, &home).await?;
    let grafana = install(&app, &session, "grafana", &home).await;

    let env = grafana.variables();
    assert_eq!(grafana.authentik_id, Some(authentik.id));
    assert_eq!(env["SSO_ENABLED"], "true");
    assert_eq!(env["SSO_URL"], "http://10.213.7.2:9000/");
    assert_eq!(env["SSO_SLUG"], format!("rizzy-{}", grafana.app_name));
    assert_eq!(env["SSO_CLIENT_SECRET"].len(), 64);
    let stack = grafana.stack().unwrap();
    let variable = |name: &str| {
        stack
            .services
            .iter()
            .find(|service| service.name == "grafana")
            .expect("grafana container")
            .env
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
    };
    assert_eq!(variable("GF_AUTH_GENERIC_OAUTH_ENABLED").as_deref(), Some("true"));
    assert_eq!(
        variable("GF_AUTH_GENERIC_OAUTH_TOKEN_URL").as_deref(),
        Some("http://10.213.7.2:9000/application/o/token/")
    );

    Ok(())
}

#[laravel::test]
async fn an_app_can_be_linked_and_unlinked_by_hand(app: Application) -> laravel::Result<()> {
    let _authentik_itself = fake(&app);
    let session = unlocked(&app).await?;
    let home = server("home", "10.213.7.2").await?;
    let forgejo = install(&app, &session, "forgejo", &home).await;
    assert_eq!(forgejo.authentik_id, None, "no Authentik yet");
    let authentik = install_ready_authentik(&app, &session, &home).await?;
    let path = format!("/services/{}", forgejo.uuid);

    // Wait out the install's own deploy, which fails at once against port 1.
    for _ in 0..50 {
        if !app::support::deploys::busy(&forgejo).await? {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let mut linked = Service::find_or_fail(forgejo.id).await?;
    link(&app, &mut linked, &authentik).await?.expect("linked");
    linked.refresh().await?;
    assert_eq!(linked.authentik_id, Some(authentik.id));
    assert!(linked.variables().contains_key("SSO_CLIENT_ID"));

    for _ in 0..50 {
        if !app::support::deploys::busy(&linked).await? {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    app.delete(format!("{path}/sign-in"))
        .with_cookies_from(&session)
        .from(&path)
        .await
        .assert_redirect();
    let unlinked = Service::find_or_fail(forgejo.id).await?;
    assert_eq!(unlinked.authentik_id, None);
    assert!(!unlinked.variables().keys().any(|key| key.starts_with("SSO_")));
    assert!(unlinked.variables().contains_key("DB_PASSWORD"));

    Ok(())
}

#[laravel::test]
async fn an_app_is_only_connected_to_an_authentik(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home", "10.213.7.2").await?;
    let grafana = install(&app, &session, "grafana", &home).await;
    let forgejo = install(&app, &session, "forgejo", &home).await;

    app.post(format!("/sso/{}/wirings", forgejo.uuid))
        .with_cookies_from(&session)
        .form([("target", format!("app:{}", grafana.uuid))])
        .await
        .assert_redirect_to("/sso");
    app.assert_database_count("sso_wirings", 0).await;
    assert_eq!(Service::find_or_fail(grafana.id).await?.authentik_id, None);

    Ok(())
}

#[laravel::test]
async fn a_domain_can_ask_for_an_authentik_sign_in(app: Application) -> laravel::Result<()> {
    let _authentik_itself = fake(&app);
    let session = unlocked(&app).await?;
    let vps = server("vps", "10.213.7.1").await?;
    let home = server("home", "10.213.7.2").await?;
    let proxy = create!(Proxy { server: &vps }).await?;
    let project = create!(Project { name: "Installed apps" }).await?;
    let authentik = install_ready_authentik(&app, &session, &home).await?;
    let web = create!(Service {
        project: &project,
        server_id: Some(home.id),
        name: "Web",
        app_name: "web-abc123",
        compose: "services:\n  web:\n    image: docker.io/library/nginx:1.27\n    ports: ['8080:80']\n",
    })
    .await?;
    let domain = create!(ServiceDomain {
        service_id: Some(web.id),
        proxy: &proxy,
        hostname: "web.example.com",
        protocol: "http",
        scope: "public",
        port: 8080,
        public_port: 443,
    })
    .await?;
    let path = format!("/services/{}", web.uuid);

    app.put(format!("/service-domains/{}", domain.uuid))
        .with_cookies_from(&session)
        .from(&path)
        .form([
            ("port", domain.port.to_string()),
            ("authentik", authentik.uuid.to_string()),
        ])
        .await
        .assert_redirect();
    assert_eq!(
        ServiceDomain::find_or_fail(domain.id).await?.authentik_id,
        Some(authentik.id)
    );

    app.put(format!("/service-domains/{}", domain.uuid))
        .with_cookies_from(&session)
        .from(&path)
        .form([("port", domain.port.to_string()), ("authentik", String::new())])
        .await
        .assert_redirect();
    assert_eq!(ServiceDomain::find_or_fail(domain.id).await?.authentik_id, None);

    app.put(format!("/service-domains/{}", domain.uuid))
        .with_cookies_from(&session)
        .from(&path)
        .form([("port", domain.port.to_string()), ("authentik", web.uuid.to_string())])
        .await
        .assert_redirect_back_with_errors(&["authentik"]);

    Ok(())
}

#[laravel::test]
async fn connecting_never_replaces_a_grafana_compose_file_somebody_wrote(app: Application) -> laravel::Result<()> {
    let _authentik_itself = fake(&app);
    let session = unlocked(&app).await?;
    let home = server("home", "10.213.7.2").await?;
    let authentik = install_ready_authentik(&app, &session, &home).await?;
    let project = create!(Project { name: "Lab" }).await?;
    let mine = "services:\n  grafana:\n    image: docker.io/grafana/grafana:12.0.0\n    volumes: ['mydata:/var/lib/grafana']\nvolumes:\n  mydata:\n";
    let mut grafana = create!(Service {
        project: &project,
        server_id: Some(home.id),
        name: "Dashboards",
        app_name: "dashboards-abc123",
        compose: mine,
        env: Some("ROOT_URL=https://grafana.example.com/\n"),
    })
    .await?;

    let refusal = link(&app, &mut grafana, &authentik).await?.expect_err("refused");
    assert!(refusal.contains("was edited"), "{refusal}");

    let grafana = Service::find_or_fail(grafana.id).await?;
    assert_eq!(grafana.compose, mine);
    assert_eq!(grafana.authentik_id, None);

    Ok(())
}

/// Installed before the machine joined WireGuard, then given public domains: Authentik and the
/// apps signing in through it follow on their next deploys.
#[laravel::test]
async fn apps_follow_wireguard_and_public_domains_and_their_authentik_address(app: Application) -> laravel::Result<()> {
    let _authentik_itself = fake(&app);
    let session = unlocked(&app).await?;
    let home = server("home", "10.213.7.2").await?;
    let vps = server("vps", "10.213.7.3").await?;
    let proxy = create!(Proxy { server: &vps }).await?;
    let mut authentik = install_ready_authentik(&app, &session, &home).await?;
    let mut grafana = install(&app, &session, "grafana", &home).await;
    for service in [&mut authentik, &mut grafana] {
        let env = service.env.as_deref().cloned().unwrap_or_default();
        let before = env.replace("BIND_IP=10.213.7.2", "BIND_IP=0.0.0.0");
        update!(service { env: Some(before) }).await?;
    }
    for (service, hostname, port) in [
        (&authentik, "auth.example.com", 9000),
        (&grafana, "grafana.example.com", 3000),
    ] {
        create!(ServiceDomain {
            service_id: Some(service.id),
            proxy: &proxy,
            hostname,
            protocol: "http",
            scope: "public",
            port,
            public_port: 443,
        })
        .await?;
    }

    let report = app::support::catalog::keep_current(&mut authentik)
        .await?
        .expect("changed");
    assert!(report.contains("ROOT_URL=https://auth.example.com/"));
    assert_eq!(authentik.variables()["BIND_IP"], "10.213.7.2");

    app::support::catalog::keep_current(&mut grafana).await?;
    let hub = app.config().section::<Hub>().clone();
    app::support::authentik::keep_current(&hub, &mut grafana).await?;
    let env = grafana.variables();
    assert_eq!(env["BIND_IP"], "10.213.7.2");
    assert_eq!(env["ROOT_URL"], "https://grafana.example.com/");
    assert_eq!(env["SSO_URL"], "https://auth.example.com/");
    assert!(env["SSO_SIGNOUT_URL"].starts_with("https://auth.example.com/application/o/rizzy-"));
    assert_eq!(app::support::catalog::keep_current(&mut grafana).await?, None, "once");

    Ok(())
}

/// A catalog Grafana already signing in through `authentik`.
async fn linked_grafana(project: &Project, server: &Server, authentik: &Service) -> laravel::Result<Service> {
    create!(Service {
        project: project,
        server_id: Some(server.id),
        name: "Grafana",
        app_name: "grafana-abc123",
        compose: "services:\n  grafana:\n    image: docker.io/grafana/grafana:13.0.0\n",
        env: Some(
            "ROOT_URL=https://grafana.example.com/\nSSO_CLIENT_SECRET=top-secret\nSSO_SLUG=rizzy-grafana-abc123\n"
        ),
        authentik_id: Some(authentik.id),
    })
    .await
}

#[laravel::test]
async fn an_authentik_something_signs_in_through_cannot_be_removed(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home", "10.213.7.2").await?;
    let project = create!(Project { name: "Lab" }).await?;
    let authentik = handmade_authentik(&project, &home).await?;
    let mut grafana = linked_grafana(&project, &home, &authentik).await?;
    let proxy = create!(Proxy { server: &home }).await?;
    let mut domain = create!(ServiceDomain {
        service_id: Some(grafana.id),
        proxy: &proxy,
        hostname: "web.example.com",
        protocol: "http",
        scope: "public",
        port: 8080,
        public_port: 443,
        authentik_id: Some(authentik.id),
    })
    .await?;
    let path = format!("/services/{}", authentik.uuid);
    let remove = async |form: &[(&str, &str)]| {
        app.delete(&path)
            .with_cookies_from(&session)
            .from(&path)
            .form(form.to_vec())
            .await
            .assert_redirect_to(&path);
    };

    remove(&[("forget", "1")]).await;
    remove(&[("volumes", "1")]).await;
    app.assert_model_exists(&authentik).await;
    app.assert_database_count("deployments", 0).await;

    update!(grafana { authentik_id: None }).await?;
    remove(&[("forget", "1")]).await;
    app.assert_model_exists(&authentik).await;

    update!(domain { authentik_id: None }).await?;
    app.delete(&path)
        .with_cookies_from(&session)
        .form([("forget", "1")])
        .await
        .assert_redirect_to(format!("/projects/{}", project.uuid));
    app.assert_model_missing(&authentik).await;

    Ok(())
}

#[laravel::test]
async fn the_sign_in_secret_is_hidden_on_the_service_page_and_survives_saving(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home", "10.213.7.2").await?;
    let project = create!(Project { name: "Lab" }).await?;
    let authentik = handmade_authentik(&project, &home).await?;
    let grafana = linked_grafana(&project, &home, &authentik).await?;
    let path = format!("/services/{}", grafana.uuid);
    let shown = "ROOT_URL=https://grafana.example.com/\nSSO_CLIENT_SECRET=(hidden)\nSSO_SLUG=rizzy-grafana-abc123\n";

    app.get(&path)
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_dont_see("top-secret")
        .assert_inertia()
        .equals("env", shown);
    app.put(&path)
        .with_cookies_from(&session)
        .from(&path)
        .form([
            ("compose", grafana.compose.clone()),
            ("env", format!("{shown}EXTRA=1\n")),
        ])
        .await
        .assert_redirect_to(&path);

    let saved = Service::find_or_fail(grafana.id).await?.variables();
    assert_eq!(saved["SSO_CLIENT_SECRET"], "top-secret");
    assert_eq!(saved["EXTRA"], "1");

    Ok(())
}

#[laravel::test]
async fn a_domain_whose_authentik_is_gone_stays_closed(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home", "10.213.7.2").await?;
    let project = create!(Project { name: "Lab" }).await?;
    let authentik = handmade_authentik(&project, &home).await?;
    let grafana = linked_grafana(&project, &home, &authentik).await?;
    let proxy = create!(Proxy { server: &home }).await?;
    let domain = create!(ServiceDomain {
        service_id: Some(grafana.id),
        proxy: &proxy,
        hostname: "web.example.com",
        protocol: "http",
        scope: "public",
        port: 8080,
        public_port: 443,
        authentik_id: Some(authentik.id),
        guarded_by_id: Some(authentik.id),
        guarded: true,
    })
    .await?;
    let config = async || {
        app::support::proxies::config(&proxy, &home)
            .await
            .map(|config| config.expect("a config").dynamic_config())
    };
    let app_address = "http://10.213.7.2:8080";
    assert!(!config().await?.contains(app_address), "its Authentik wasn't seen yet");
    seen(&authentik).await?;
    let guarded = config().await?;
    assert!(guarded.contains("http://10.213.7.2:9000/outpost.goauthentik.io/auth/traefik"));
    assert!(guarded.contains(app_address));

    authentik.delete().await?;

    let domain = ServiceDomain::find_or_fail(domain.id).await?;
    assert_eq!(domain.authentik_id, None);
    let closed = config().await?;
    assert!(closed.contains("Host(`web.example.com`)"), "still answered, with a 503");
    assert!(closed.contains("servers: []"), "{closed}");
    assert!(!closed.contains(app_address), "{closed}");

    let path = format!("/services/{}", grafana.uuid);
    app.put(format!("/service-domains/{}", domain.uuid))
        .with_cookies_from(&session)
        .from(&path)
        .form([("port", domain.port.to_string()), ("authentik", String::new())])
        .await
        .assert_redirect_to(&path);
    let opened = config().await?;
    assert!(opened.contains(app_address), "open once someone says so");
    assert!(!opened.contains("servers: []"));

    Ok(())
}

#[laravel::test]
async fn an_app_that_replaced_authentik_does_not_open_what_it_guarded(app: Application) -> laravel::Result<()> {
    let home = server("home", "10.213.7.2").await?;
    let project = create!(Project { name: "Lab" }).await?;
    let mut authentik = handmade_authentik(&project, &home).await?;
    let grafana = linked_grafana(&project, &home, &authentik).await?;
    let proxy = create!(Proxy { server: &home }).await?;
    create!(ServiceDomain {
        service_id: Some(grafana.id),
        proxy: &proxy,
        hostname: "web.example.com",
        protocol: "http",
        scope: "public",
        port: 8080,
        public_port: 443,
        authentik_id: Some(authentik.id),
        guarded_by_id: Some(authentik.id),
        guarded: true,
    })
    .await?;

    let hub = app.config().section::<Hub>().clone();
    let config = async || {
        app::support::proxies::config(&proxy, &home)
            .await
            .map(|config| config.expect("a config").dynamic_config())
    };
    let nginx = |port: &str| format!("image: docker.io/library/nginx:1.27\n    ports: ['{port}']\n");
    let web_server = "image: ghcr.io/goauthentik/server:2026.11.0\n    command: server\n    ports: ['${PORT}:9000']\n";

    for replaced in [
        "services:\n  web:\n    ".to_owned() + &nginx("9000:80"),
        // Its worker still runs the same image...
        AUTHENTIK.replacen(web_server, &nginx("9000:80"), 1),
        // ...and here its web server too, on another port.
        AUTHENTIK.replacen("${PORT}:9000", "9001:9000", 1) + "  web:\n    " + &nginx("9000:80"),
    ] {
        seen(&authentik).await?;
        update!(authentik { compose: replaced }).await?;
        assert!(
            config().await?.contains("outpost.goauthentik.io"),
            "nothing is deployed yet"
        );

        // It may not start while a proxy still asks its address: port 1 takes no config...
        let mut deployment = create!(Deployment {
            service: &authentik,
            action: "deploy",
            status: "queued",
        })
        .await?;
        deploys::running(deployment.id, Action::Deploy, hub.clone()).await?;
        deployment.refresh().await?;
        assert_eq!(deployment.status, "failed");
        let log = deployment.log.unwrap_or_default();
        assert!(log.contains("couldn't be told to stop that first"), "{log}");

        let closed = config().await?;
        assert!(!closed.contains("outpost.goauthentik.io"), "{closed}");
        assert!(closed.contains("servers: []"), "{closed}");
    }

    Ok(())
}

#[laravel::test]
async fn an_authentik_the_hub_itself_signs_in_with_cannot_be_removed(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home", "10.213.7.2").await?;
    let project = create!(Project { name: "Lab" }).await?;
    let authentik = handmade_authentik(&project, &home).await?;
    let mut provider = create!(SsoProvider {
        name: "Home",
        issuer: "https://auth.example.com/application/o/rizzy-hub/",
        client_id: "id",
        client_secret: "secret",
        scopes: "openid",
        enabled: true,
    })
    .await?;
    let path = format!("/services/{}", authentik.uuid);
    let forget = async || {
        app.delete(&path)
            .with_cookies_from(&session)
            .from(&path)
            .form([("forget", "1")])
            .await
    };

    forget().await.assert_redirect_to(&path);
    app.assert_model_exists(&authentik).await;

    update!(provider { enabled: false }).await?;
    forget().await.assert_redirect_to(format!("/projects/{}", project.uuid));
    app.assert_model_missing(&authentik).await;

    Ok(())
}
