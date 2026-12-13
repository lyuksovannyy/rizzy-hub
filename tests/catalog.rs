use app::models::{Database, Project, Proxy, Server, Service, ServiceDomain, User};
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

    app.post(format!("/projects/{}/installs", project.uuid))
        .with_cookies_from(&session)
        .form([("app", "forgejo".to_owned()), ("server", home.uuid.to_string())])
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
    let project = create!(Project { name: "Lab" }).await?;

    app.post(format!("/projects/{}/installs", project.uuid))
        .with_cookies_from(&session)
        .form([
            ("app", "grafana".to_owned()),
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
    let project = create!(Project { name: "Lab" }).await?;
    let path = format!("/projects/{}", project.uuid);

    app.post(format!("{path}/installs"))
        .with_cookies_from(&session)
        .from(&path)
        .form([("app", "grafana".to_owned()), ("server", outside.uuid.to_string())])
        .await
        .assert_redirect_back_with_errors(&["server"]);
    app.post(format!("{path}/installs"))
        .with_cookies_from(&session)
        .from(&path)
        .form([("app", "grafana"), ("server", "local"), ("hostname", "g.example.com")])
        .await
        .assert_redirect_back_with_errors(&["hostname"]);
    app.post(format!("{path}/installs"))
        .with_cookies_from(&session)
        .from(&path)
        .form([("app", "wordpress"), ("server", "local")])
        .await
        .assert_redirect_back_with_errors(&["app"]);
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
    let project = create!(Project { name: "Lab" }).await?;

    app.post(format!("/projects/{}/installs", project.uuid))
        .with_cookies_from(&session)
        .form([("app", "grafana"), ("server", "local")])
        .await
        .assert_redirect();

    let service = Service::query().first().await?.expect("installed");
    assert_eq!(service.server_id, None);
    assert_eq!(service.variables()["BIND_IP"], "10.213.7.9");
    assert_eq!(service.variables()["ROOT_URL"], "http://10.213.7.9:3000/");

    Ok(())
}
