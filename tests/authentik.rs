use app::models::{Project, Proxy, Server, Service, ServiceDomain, User};
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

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

async fn install(app: &Application, session: &TestResponse, project: &Project, key: &str, server: &Server) -> Service {
    app.post(format!("/projects/{}/installs", project.uuid))
        .with_cookies_from(session)
        .form([("app", key.to_owned()), ("server", server.uuid.to_string())])
        .await
        .assert_redirect();

    Service::query()
        .order_by(Service::id.desc())
        .first()
        .await
        .unwrap()
        .expect("installed")
}

#[laravel::test]
async fn grafana_installed_next_to_authentik_signs_in_through_it(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home", "10.213.7.2").await?;
    let project = create!(Project { name: "Lab" }).await?;

    let authentik = install(&app, &session, &project, "authentik", &home).await;
    let grafana = install(&app, &session, &project, "grafana", &home).await;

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
    let session = unlocked(&app).await?;
    let home = server("home", "10.213.7.2").await?;
    let project = create!(Project { name: "Lab" }).await?;
    let forgejo = install(&app, &session, &project, "forgejo", &home).await;
    assert_eq!(forgejo.authentik_id, None, "no Authentik yet");
    let elsewhere = create!(Project { name: "Identity" }).await?;
    let authentik = install(&app, &session, &elsewhere, "authentik", &home).await;
    let path = format!("/services/{}", forgejo.uuid);

    // Wait out the install's own deploy, which fails at once against port 1.
    for _ in 0..50 {
        if !app::support::deploys::busy(&forgejo).await? {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    app.post(format!("{path}/sign-in"))
        .with_cookies_from(&session)
        .from(&path)
        .form([("authentik", authentik.uuid.to_string())])
        .await
        .assert_redirect();
    let linked = Service::find_or_fail(forgejo.id).await?;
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
async fn only_catalog_apps_sign_in_and_only_through_authentik(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home", "10.213.7.2").await?;
    let project = create!(Project { name: "Lab" }).await?;
    let grafana = install(&app, &session, &project, "grafana", &home).await;
    let other_grafana = install(&app, &session, &project, "grafana", &home).await;
    let path = format!("/services/{}", grafana.uuid);

    app.post(format!("{path}/sign-in"))
        .with_cookies_from(&session)
        .from(&path)
        .form([("authentik", other_grafana.uuid.to_string())])
        .await
        .assert_redirect_back_with_errors(&["authentik"]);
    assert_eq!(Service::find_or_fail(grafana.id).await?.authentik_id, None);

    Ok(())
}

#[laravel::test]
async fn a_domain_can_ask_for_an_authentik_sign_in(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let vps = server("vps", "10.213.7.1").await?;
    let home = server("home", "10.213.7.2").await?;
    let proxy = create!(Proxy { server: &vps }).await?;
    let project = create!(Project { name: "Lab" }).await?;
    let authentik = install(&app, &session, &project, "authentik", &home).await;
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

    app.put(format!("/service-domains/{}/guard", domain.uuid))
        .with_cookies_from(&session)
        .from(&path)
        .form([("authentik", authentik.uuid.to_string())])
        .await
        .assert_redirect();
    assert_eq!(
        ServiceDomain::find_or_fail(domain.id).await?.authentik_id,
        Some(authentik.id)
    );

    app.put(format!("/service-domains/{}/guard", domain.uuid))
        .with_cookies_from(&session)
        .from(&path)
        .form([("authentik", "")])
        .await
        .assert_redirect();
    assert_eq!(ServiceDomain::find_or_fail(domain.id).await?.authentik_id, None);

    app.put(format!("/service-domains/{}/guard", domain.uuid))
        .with_cookies_from(&session)
        .from(&path)
        .form([("authentik", web.uuid.to_string())])
        .await
        .assert_redirect_back_with_errors(&["authentik"]);

    Ok(())
}
