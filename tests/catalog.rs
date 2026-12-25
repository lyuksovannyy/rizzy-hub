use app::models::{Database, Project, Proxy, Server, Service, ServiceDomain, User};
use laravel::model::{create, update};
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

/// Port 1 on loopback refuses at once, so the background deploy fails fast instead of hanging.
async fn server(name: &str, wg_address: Option<&str>) -> laravel::Result<Server> {
    create!(Server {
        name,
        host: "127.0.0.1",
        port: 1,
        username: "podman",
        public_key: "",
        wg_address: wg_address,
    })
    .await
}

#[laravel::test]
async fn an_app_installs_on_a_server_bound_to_its_wireguard_address(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home", Some("10.213.7.2")).await?;
    let project = create!(Project { name: "Lab" }).await?;
    create!(Service {
        project: &project,
        server_id: Some(home.id),
        name: "Web",
        app_name: "web-abc123",
        compose: "services:\n  web:\n    image: docker.io/library/nginx:1.27\n    ports: ['3000:80']\n",
    })
    .await?;

    app.post("/apps/forgejo/installs")
        .with_cookies_from(&session)
        .form([("server", home.uuid.to_string())])
        .await
        .assert_redirect();

    let service = Service::query()
        .filter(Service::name.eq("Forgejo"))
        .first()
        .await?
        .expect("installed");
    let env = service.variables();
    assert_eq!(service.server_id, Some(home.id));
    assert_eq!(env["BIND_IP"], "10.213.7.2");
    assert_eq!(env["PORT"], "3001", "3000 is taken on that server");
    assert_eq!(env["SSH_PORT"], "2222");
    assert_eq!(env["ROOT_URL"], "http://10.213.7.2:3001/");
    assert_eq!(env["DB_PASSWORD"].len(), 40);

    let database = Database::query().first().await?.expect("database adopted");
    assert_eq!(database.service_id, Some(service.id));
    assert_eq!(database.engine, "postgres");
    assert_eq!(database.container, format!("{}-db", service.app_name));
    app.assert_database_count("deployments", 1).await;

    Ok(())
}

#[laravel::test]
async fn a_domain_given_at_install_is_routed_and_becomes_the_root_url(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let vps = server("vps", Some("10.213.7.1")).await?;
    let home = server("home", Some("10.213.7.2")).await?;
    let proxy = create!(Proxy { server: &vps }).await?;

    app.post("/apps/grafana/installs")
        .with_cookies_from(&session)
        .form([
            ("server", home.uuid.to_string()),
            ("hostname", "grafana.example.com".to_owned()),
            ("proxy", proxy.uuid.to_string()),
        ])
        .await
        .assert_redirect();

    let service = Service::query().first().await?.expect("installed");
    assert_eq!(service.variables()["ROOT_URL"], "https://grafana.example.com/");
    let domain = ServiceDomain::query().first().await?.expect("domain attached");
    assert_eq!(domain.service_id, Some(service.id));
    assert_eq!(domain.port, 3000);
    app.assert_database_count("databases", 0).await;

    Ok(())
}

#[laravel::test]
async fn installs_are_refused_where_they_could_not_be_reached(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let outside = server("outside", None).await?;
    let path = "/apps/grafana";

    app.post(format!("{path}/installs"))
        .with_cookies_from(&session)
        .from(path)
        .form([("server", outside.uuid.to_string())])
        .await
        .assert_redirect_back_with_errors(&["server"]);
    app.post(format!("{path}/installs"))
        .with_cookies_from(&session)
        .from(path)
        .form([("server", "local"), ("hostname", "g.example.com")])
        .await
        .assert_redirect_back_with_errors(&["hostname"]);
    app.post("/apps/wordpress/installs")
        .with_cookies_from(&session)
        .form([("server", "local")])
        .await
        .assert_status(404);
    app.assert_database_count("services", 0).await;

    Ok(())
}

#[laravel::test]
async fn on_the_hubs_own_machine_an_app_listens_on_its_wireguard_address(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    create!(Server {
        name: "hub",
        host: "127.0.0.1",
        port: 1,
        username: "podman",
        public_key: "",
        wg_address: Some("10.213.7.9"),
        local: true,
    })
    .await?;

    app.post("/apps/grafana/installs")
        .with_cookies_from(&session)
        .form([("server", "local")])
        .await
        .assert_redirect();

    let service = Service::query().first().await?.expect("installed");
    assert_eq!(service.server_id, None);
    assert_eq!(service.variables()["BIND_IP"], "10.213.7.9");
    assert_eq!(service.variables()["ROOT_URL"], "http://10.213.7.9:3000/");

    Ok(())
}

#[laravel::test]
async fn an_app_tab_lists_every_host_and_finds_installs_by_image(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home", Some("10.213.7.2")).await?;
    server("outside", None).await?;
    let project = create!(Project { name: "Lab" }).await?;
    create!(Service {
        project: &project,
        server_id: Some(home.id),
        name: "Dashboards",
        app_name: "dashboards-abc123",
        compose: "services:\n  grafana:\n    image: docker.io/grafana/grafana:12.0.0\n",
    })
    .await?;

    app.get("/apps/grafana")
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Apps/Show")
        .has_count("hosts", 3)
        .equals("hosts.0.key", "local")
        .has_count("hosts.0.installs", 0)
        .equals("hosts.1.name", "home")
        .equals("hosts.1.installs.0.name", "Dashboards")
        .equals("hosts.1.installs.0.project", "Lab")
        .equals("hosts.2.reason", "outside isn't on the WireGuard network yet.");

    app.get("/apps/forgejo")
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("hosts.1.installs", 0);
    app.get("/apps/wordpress")
        .with_cookies_from(&session)
        .await
        .assert_status(404);

    Ok(())
}

#[laravel::test]
async fn forgejo_starts_closed_with_an_admin_for_the_hub_to_make(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home", Some("10.213.7.2")).await?;

    app.post("/apps/forgejo/installs")
        .with_cookies_from(&session)
        .form([("server", home.uuid.to_string())])
        .await
        .assert_redirect();

    let service = Service::query().first().await?.expect("installed");
    let env = service.variables();
    assert_eq!(env["DISABLE_REGISTRATION"], "true");
    assert_eq!(env["ADMIN_USERNAME"], "egor");
    assert_eq!(env["ADMIN_EMAIL"], "egor@example.test");
    assert!(!env.contains_key("ADMIN_PASSWORD"), "Forgejo makes it up once it runs");
    let stack = service.stack().unwrap();
    let forgejo = stack.services.iter().find(|s| s.name == "forgejo").expect("forgejo");
    assert!(
        forgejo
            .env
            .contains(&("FORGEJO__service__DISABLE_REGISTRATION".into(), "true".into()))
    );
    assert!(!forgejo.env.iter().any(|(key, _)| key.starts_with("ADMIN_")));

    Ok(())
}

#[laravel::test]
async fn installs_go_into_one_apps_project(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home", Some("10.213.7.2")).await?;

    for key in ["grafana", "forgejo"] {
        app.post(format!("/apps/{key}/installs"))
            .with_cookies_from(&session)
            .form([("server", home.uuid.to_string())])
            .await
            .assert_redirect();
    }

    let projects = Project::query().get().await?;
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].name, "Apps");
    app.assert_database_count("services", 2).await;

    Ok(())
}

#[laravel::test]
async fn forgejo_may_send_webhooks_to_the_hub_and_older_installs_catch_up(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home", Some("10.213.7.2")).await?;
    let hub_host = url::Url::parse(&app.config().app.url)?
        .host_str()
        .expect("a host")
        .to_owned();

    app.post("/apps/forgejo/installs")
        .with_cookies_from(&session)
        .form([("server", home.uuid.to_string())])
        .await
        .assert_redirect();
    let mut service = Service::query()
        .filter(Service::name.eq("Forgejo"))
        .first()
        .await?
        .expect("installed");
    assert_eq!(service.variables()["HUB_HOST"], hub_host);
    assert!(service.compose.contains("ALLOWED_HOST_LIST: external,${HUB_HOST}"));
    assert_eq!(app::support::catalog::keep_current(&mut service).await?, None);

    let older = service
        .compose
        .lines()
        .filter(|line| !line.contains("ALLOWED_HOST_LIST"))
        .collect::<Vec<_>>()
        .join("\n");
    let env = service
        .env
        .as_deref()
        .map(String::as_str)
        .unwrap_or_default()
        .replace(&format!("HUB_HOST={hub_host}\n"), "");
    update!(service {
        compose: older,
        env: Some(env),
    })
    .await?;

    let report = app::support::catalog::keep_current(&mut service)
        .await?
        .expect("changed");
    assert!(report.contains(&format!("HUB_HOST={hub_host}")), "{report}");
    assert!(service.compose.contains("ALLOWED_HOST_LIST"));
    assert_eq!(service.variables()["HUB_HOST"], hub_host);

    Ok(())
}
