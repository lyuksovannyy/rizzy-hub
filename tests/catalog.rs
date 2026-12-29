use app::models::{
    AgentInstance, AppInstall, Database, Deployment, DnsProvider, InstallRole, Project, Proxy, S3Destination, Server,
    Service, ServiceDomain, User,
};
use laravel::http::client;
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

    Ok(sign_in(app).await)
}

/// A session of its own, unlocked.
async fn sign_in(app: &Application) -> TestResponse {
    let login = app
        .post("/login")
        .form([("email", "egor@example.test"), ("password", "correct-horse")])
        .await;

    app.post("/unlock")
        .with_cookies_from(&login)
        .form([("password", "correct-horse")])
        .await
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

/// A server the internet reaches at `public`.
async fn server_at(name: &str, wg_address: &str, public: &str) -> laravel::Result<Server> {
    let mut server = server(name, Some(wg_address)).await?;
    update!(server {
        wg_endpoint: Some(public)
    })
    .await?;

    Ok(server)
}

/// A connected account that holds example.com.
async fn cloudflare_with_example_com() -> laravel::Result<client::HttpFake> {
    create!(DnsProvider {
        name: "Main",
        kind: "cloudflare",
        token: "cf-token"
    })
    .await?;

    Ok(client::fake().with(
        "api.cloudflare.com/*",
        json!({
            "success": true, "errors": [],
            "result": [{ "id": "zone", "name": "example.com", "status": "active" }],
            "result_info": { "page": 1, "total_pages": 1 },
        }),
    ))
}

#[laravel::test]
async fn an_app_avoids_the_port_of_a_database_and_of_a_stopped_service(_app: Application) -> laravel::Result<()> {
    let nas = server("nas", Some("10.213.7.2")).await?;
    let project = create!(Project { name: "Lab" }).await?;
    // Nobody can read its saved file any more, so only its last deploy says what it holds.
    let blog = create!(Service {
        project: &project,
        server_id: Some(nas.id),
        name: "Blog",
        app_name: "blog-abc123",
        compose: "services: [",
    })
    .await?;
    let free = async || app::support::catalog::free_port(Some(nas.id), 3000).await;
    assert_eq!(free().await?, Ok(3000));

    let ran = "services:\n  web:\n    image: x\n    ports: ['3000:80']\n";
    for (action, compose) in [("deploy", Some(ran)), ("stop", None)] {
        create!(Deployment {
            service: &blog,
            server_id: blog.server_id,
            action,
            status: "succeeded",
            compose,
        })
        .await?;
    }
    assert_eq!(free().await?, Ok(3001));
    create!(Database {
        project: &project,
        server_id: Some(nas.id),
        name: "main",
        engine: "postgres",
        container: "main-abc123",
        port: 3001,
    })
    .await?;
    assert_eq!(free().await?, Ok(3002));

    let forgejo = app::support::catalog::find("forgejo").expect("in the catalog");
    let placed = app::support::catalog::place(forgejo, Some(nas.id), Some(&nas), None).await?;
    assert_eq!(placed.expect("a place").web_port, 3002);

    Ok(())
}

#[laravel::test]
async fn an_app_gets_a_port_its_server_can_open_or_is_not_installed(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let mut nas = server("nas", Some("10.213.7.3")).await?;
    let report = json!({ "checks": [], "port_start": 4096 });
    update!(nas {
        preflight: Some(report.to_string())
    })
    .await?;
    let install = async || {
        app.post("/apps/forgejo/installs")
            .with_cookies_from(&session)
            .from("/apps/forgejo")
            .form([("server", nas.uuid.to_string())])
            .await
    };
    let project = create!(Project { name: "Lab" }).await?;
    let mut shop = create!(Service {
        project: &project,
        server_id: Some(nas.id),
        name: "Shop",
        app_name: "shop-abc123",
        compose: "services:\n  web:\n    image: x\n    ports: ['4000-65535:4000-65535']\n",
    })
    .await?;

    install().await.assert_invalid_messages(&[(
        "server",
        "No port from 4096 up is free on nas. Change one of a service there first.",
    )]);
    assert_eq!(Service::query().count().await?, 1);
    assert_eq!(AppInstall::query().count().await?, 0);

    update!(shop { compose: "" }).await?;
    install().await.assert_redirect().assert_valid(&[]);
    let service = Service::query()
        .filter(Service::name.eq("Forgejo"))
        .first_or_fail()
        .await?;
    let port = service.variables()["PORT"].parse::<u16>().unwrap();
    assert!(port >= 4096, "{port}");

    Ok(())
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
    let vps = server_at("vps", "10.213.7.1", "203.0.113.10").await?;
    let home = server("home", Some("10.213.7.2")).await?;
    create!(Proxy { server: &vps }).await?;
    let _http = cloudflare_with_example_com().await?;

    app.post("/apps/grafana/installs")
        .with_cookies_from(&session)
        .form([
            ("server", home.uuid.to_string()),
            ("hostname", "grafana.example.com".to_owned()),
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

/// A service somebody wrote by hand: the catalog's image, none of its variables.
async fn handmade(name: &str, image: &str, server: &Server) -> laravel::Result<Service> {
    let project = create!(Project { name: "Lab" }).await?;
    create!(Service {
        project: &project,
        server_id: Some(server.id),
        name,
        app_name: Service::app_name_for(name),
        compose: format!("services:\n  app:\n    image: {image}\n"),
    })
    .await
}

#[laravel::test]
async fn the_catalog_lists_every_app_with_its_rule_and_where_it_runs(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home", Some("10.213.7.2")).await?;
    let mut dashboards = handmade("Dashboards", "docker.io/grafana/grafana:12.0.0", &home).await?;
    update!(dashboards {
        color: Some("teal".to_owned())
    })
    .await?;
    handmade("Web", "docker.io/library/nginx:1.27", &home).await?;

    app.get("/apps")
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Apps/Index")
        .has_count("catalog", 5)
        .equals("catalog.0.key", "forgejo")
        .equals("catalog.0.topology", "single")
        .equals("catalog.0.blocked", serde_json::Value::Null)
        .equals("catalog.1.key", "t3code")
        .equals("catalog.1.topology", "per_server")
        .has_count("catalog.1.installs", 0)
        .equals("catalog.2.key", "authentik")
        .equals("catalog.2.topology", "core_with_outposts")
        .equals("catalog.3.key", "grafana")
        .has_count("catalog.3.installs", 1)
        .equals("catalog.3.installs.0.name", "Dashboards")
        .equals("catalog.3.installs.0.icon", "brand:grafana")
        .equals("catalog.3.installs.0.color", "teal")
        .equals("catalog.3.installs.0.host.name", "home")
        .equals("catalog.3.installs.0.managed", false)
        .equals(
            "catalog.3.blocked",
            "Grafana already runs on home, and a hub takes only one. Remove the service Dashboards first to move it.",
        );

    Ok(())
}

#[laravel::test]
async fn an_apps_page_says_why_a_machine_cannot_take_it(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    server("home", Some("10.213.7.2")).await?;
    server("outside", None).await?;
    let mut gone = server("gone", Some("10.213.7.3")).await?;
    update!(gone { status: "unreachable" }).await?;

    app.get("/apps/forgejo")
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Apps/Show")
        .has_count("app.hosts", 4)
        .equals("app.hosts.0.key", "local")
        .equals("app.hosts.0.reason", serde_json::Value::Null)
        .equals("app.hosts.1.name", "gone")
        .equals(
            "app.hosts.1.reason",
            "gone was unreachable when last checked. Check it again on its server page.",
        )
        .equals("app.hosts.2.reason", serde_json::Value::Null)
        .equals(
            "app.hosts.3.reason",
            "outside isn't in the WireGuard network yet. Connect it on its server page first.",
        );
    app.post("/apps/forgejo/installs")
        .with_cookies_from(&session)
        .from("/apps")
        .form([("server", gone.uuid.to_string())])
        .await
        .assert_redirect_back_with_errors(&["server"]);
    app.assert_database_count("services", 0).await;
    app.get("/apps/wordpress")
        .with_cookies_from(&session)
        .await
        .assert_status(404);

    Ok(())
}

#[laravel::test]
async fn a_second_copy_is_refused_naming_the_machine_of_the_first(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home", Some("10.213.7.2")).await?;
    let vps = server("vps", Some("10.213.7.1")).await?;
    let admin = [
        ("name", "Egor"),
        ("username", "egor"),
        ("email", "egor@example.test"),
        ("password", "long enough one"),
        ("password_confirmation", "long enough one"),
    ];

    for (path, name) in [
        ("/apps/forgejo/installs", "Forgejo"),
        ("/apps/grafana/installs", "Grafana"),
        ("/sso", "Authentik"),
    ] {
        let install = async |server: &Server| {
            let mut form = vec![("server", server.uuid.to_string())];
            form.extend(admin.map(|(key, value)| (key, value.to_owned())));
            app.post(path)
                .with_cookies_from(&session)
                .from("/apps")
                .form(form)
                .await
        };
        install(&home).await.assert_redirect().assert_valid(&[]);
        let refusal = format!(
            "{name} already runs on home, and a hub takes only one. Remove the service {name} first to move it."
        );
        install(&vps)
            .await
            .assert_redirect_back()
            .assert_invalid_messages(&[("server", &refusal)]);
    }
    app.assert_database_count("services", 3).await;
    app.assert_database_count("app_installs", 3).await;

    Ok(())
}

#[laravel::test]
async fn of_two_installs_at_once_only_one_wins(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home", Some("10.213.7.2")).await?;
    let vps = server("vps", Some("10.213.7.1")).await?;
    let post = |path: &'static str, server: &Server| {
        app.post(path).with_cookies_from(&session).from("/apps").form([
            ("server", server.uuid.to_string()),
            ("name", "Egor".to_owned()),
            ("username", "egor".to_owned()),
            ("email", "egor@example.test".to_owned()),
            ("password", "long enough one".to_owned()),
            ("password_confirmation", "long enough one".to_owned()),
        ])
    };

    for path in ["/apps/forgejo/installs", "/apps/grafana/installs", "/sso"] {
        let before = Service::query().count().await?;
        let (first, second) = tokio::join!(post(path, &home), post(path, &vps));
        first.assert_redirect();
        second.assert_redirect();
        assert_eq!(Service::query().count().await?, before + 1, "{path}");
        idle().await?;
    }

    Ok(())
}

#[laravel::test]
async fn of_two_t3_code_installs_on_one_server_only_one_wins(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home", Some("10.213.7.2")).await?;
    let post = |path: String| {
        app.post(path)
            .with_cookies_from(&session)
            .from("/apps")
            .form([("server", home.uuid.to_string())])
    };

    let (from_the_catalog, from_the_ai_page) = tokio::join!(
        post("/apps/t3code/installs".to_owned()),
        post(format!("/ai/servers/{}/instance", home.uuid))
    );
    from_the_catalog.assert_redirect();
    from_the_ai_page.assert_redirect();
    app.assert_database_count("agent_instances", 1).await;
    app.assert_database_count("services", 1).await;

    Ok(())
}

/// Waits for the background deploys, which fail at once against port 1.
async fn idle() -> laravel::Result<()> {
    for _ in 0..100 {
        let mut busy = false;
        for service in Service::query().get().await? {
            busy |= app::support::deploys::busy(&service).await?;
        }
        if !busy {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }

    Ok(())
}

/// What stops the second request when the first one's service isn't visible to it yet.
#[laravel::test]
async fn the_database_itself_takes_one_holder_of_an_apps_key(_app: Application) -> laravel::Result<()> {
    let home = server("home", Some("10.213.7.2")).await?;
    let first = handmade("One", "codeberg.org/forgejo/forgejo:17.0", &home).await?;
    let second = handmade("Two", "codeberg.org/forgejo/forgejo:17.0", &home).await?;
    let claim = async |service: &Service| {
        create!(AppInstall {
            service: service,
            app_key: "forgejo",
            role: InstallRole::Instance,
            singleton_key: Some("forgejo"),
        })
        .await
    };

    claim(&first).await?;
    let error = claim(&second).await.expect_err("the key is taken");
    assert!(laravel::db::is_unique_violation(&error), "{error}");

    first.delete().await?;
    claim(&second).await?;

    Ok(())
}

#[laravel::test]
async fn a_service_that_became_something_else_gives_its_place_up(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home", Some("10.213.7.2")).await?;
    let install = async || {
        app.post("/apps/forgejo/installs")
            .with_cookies_from(&session)
            .from("/apps")
            .form([("server", home.uuid.to_string())])
            .await
    };
    install().await.assert_redirect();
    let mut service = Service::query().first().await?.expect("installed");

    update!(service { compose: "services: [" }).await?;
    install().await.assert_redirect_back_with_errors(&["server"]);
    app.get("/apps/forgejo")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .has_count("app.installs", 1);
    update!(service {
        compose: "services:\n  web:\n    image: docker.io/library/nginx:1.27\n"
    })
    .await?;
    install().await.assert_redirect().assert_valid(&[]);
    app.assert_database_count("services", 2).await;

    // The new holder keeps it, whoever asks.
    app::support::catalog::release(app::support::catalog::find("forgejo").expect("in the catalog")).await?;
    app.assert_database_count("app_installs", 1).await;

    Ok(())
}

#[laravel::test]
async fn t3_code_installs_from_the_catalog_once_per_server(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home", Some("10.213.7.2")).await?;
    let vps = server("vps", Some("10.213.7.1")).await?;
    let install = async |server: &str| {
        app.post("/apps/t3code/installs")
            .with_cookies_from(&session)
            .from("/apps")
            .form([("server", server.to_owned())])
            .await
    };

    install(&home.uuid.to_string()).await.assert_redirect_to("/apps");
    install(&vps.uuid.to_string()).await.assert_redirect_to("/apps");
    install(&home.uuid.to_string())
        .await
        .assert_redirect_back_with_errors(&["server"]);
    install("local").await.assert_redirect_back_with_errors(&["server"]);
    app.assert_database_count("agent_instances", 2).await;

    app.get("/apps")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .has_count("catalog.1.installs", 2)
        .equals("catalog.1.installs.0.main", true)
        .equals("catalog.1.installs.0.managed", true)
        .equals("catalog.1.hosts.1.reason", "T3 Code is already on it.")
        .has_count("catalog.0.installs", 0);

    Ok(())
}

/// A service may contain more than one app but has one record, and an image only named like an app
/// or commented out isn't one.
#[laravel::test]
async fn the_migration_gives_a_service_with_two_apps_one_record(app: Application) -> laravel::Result<()> {
    let home = server("home", Some("10.213.7.2")).await?;
    let project = create!(Project { name: "Lab" }).await?;
    let service = async |name: &str, images: &str| {
        create!(Service {
            project: &project,
            server_id: Some(home.id),
            name,
            app_name: Service::app_name_for(name),
            compose: format!("services:\n{images}    ports: ['${{BIND_IP}}:3000:3000']\n"),
        })
        .await
    };
    service(
        "Renderer",
        "  app:\n    image: docker.io/grafana/grafana-image-renderer:4.0.0\n",
    )
    .await?;
    service(
        "Web",
        "  app:\n    # image: docker.io/grafana/grafana:12.0.0\n    image: docker.io/library/nginx:1.27\n",
    )
    .await?;
    let both = service(
        "Both",
        "  grafana:\n    image: docker.io/grafana/grafana:12.0.0\n  git:\n    image: 'codeberg.org/forgejo/forgejo:17.0'\n",
    )
    .await?;
    let forgejo = service("Forgejo", "  git:\n    image: codeberg.org/forgejo/forgejo:17.0\n").await?;

    laravel::db::table("migrations")
        .filter(laravel::db::col("migration").eq("2026_12_25_300001_create_app_installs_table"))
        .delete()
        .await?;
    app.command("migrate --force").await.assert_successful();

    let recorded: Vec<(String, u64)> = AppInstall::query()
        .order_by(AppInstall::app_key.asc())
        .get()
        .await?
        .into_iter()
        .map(|row| (row.app_key, row.service_id))
        .collect();
    assert_eq!(recorded, [("forgejo".into(), forgejo.id), ("grafana".into(), both.id)]);

    Ok(())
}

/// What the services of a hub from before the catalog kept records turn into.
#[laravel::test]
async fn the_migration_records_the_oldest_copy_of_each_app(app: Application) -> laravel::Result<()> {
    let home = server("home", Some("10.213.7.2")).await?;
    let project = create!(Project { name: "Installed apps" }).await?;
    let from_the_catalog = async |name: &str, key: &str| {
        create!(Service {
            project: &project,
            server_id: Some(home.id),
            name,
            app_name: Service::app_name_for(name),
            compose: app::support::catalog::find(key).expect("in the catalog").compose,
            env: Some("BIND_IP=10.213.7.2\nPORT=3000\nLOKI_PORT=3100\n".to_owned()),
        })
        .await
    };
    handmade("Handmade", "docker.io/grafana/grafana:12.0.0", &home).await?;
    let grafana = from_the_catalog("Grafana", "grafana").await?;
    from_the_catalog("Grafana 2", "grafana").await?;
    let authentik = from_the_catalog("Authentik", "authentik").await?;
    let agents = from_the_catalog("T3 Code home", "t3code").await?;
    create!(AgentInstance {
        server: &home,
        service: &agents,
        main: true,
    })
    .await?;

    for _ in 0..2 {
        laravel::db::table("migrations")
            .filter(laravel::db::col("migration").eq("2026_12_25_300001_create_app_installs_table"))
            .delete()
            .await?;
        app.command("migrate --force").await.assert_successful();
    }

    let recorded: Vec<(String, u64, InstallRole, Option<String>)> = AppInstall::query()
        .order_by(AppInstall::app_key.asc())
        .get()
        .await?
        .into_iter()
        .map(|row| (row.app_key, row.service_id, row.role, row.singleton_key))
        .collect();
    assert_eq!(
        recorded,
        [
            (
                "authentik".into(),
                authentik.id,
                InstallRole::Core,
                Some("authentik".into())
            ),
            (
                "grafana".into(),
                grafana.id,
                InstallRole::Instance,
                Some("grafana".into())
            ),
            ("t3code".into(), agents.id, InstallRole::Instance, None),
        ]
    );
    let detected = app::support::catalog::installed()
        .await?
        .into_iter()
        .filter(|install| install.record.is_none())
        .map(|install| install.service.name)
        .collect::<Vec<_>>();
    assert_eq!(detected, ["Handmade", "Grafana 2"]);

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
async fn installs_go_into_one_project_of_their_own(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    // Somebody's own, called like the tab was once.
    let own = create!(Project { name: "Apps" }).await?;
    let home = server("home", Some("10.213.7.2")).await?;

    for key in ["grafana", "forgejo"] {
        app.post(format!("/apps/{key}/installs"))
            .with_cookies_from(&session)
            .form([("server", home.uuid.to_string())])
            .await
            .assert_redirect();
    }

    let projects = Project::query().filter(Project::id.ne(own.id)).get().await?;
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].name, "Installed apps");
    assert_eq!(projects[0].services().count().await?, 2);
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
        .filter(|line| {
            !["ALLOWED_HOST_LIST", "# Forgejo sends webhooks", "# LAN or WireGuard"]
                .iter()
                .any(|added| line.contains(added))
        })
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
    assert!(report.contains("Compose file"), "{report}");
    assert!(service.compose.contains("ALLOWED_HOST_LIST"));
    assert_eq!(service.variables()["HUB_HOST"], hub_host);

    Ok(())
}

#[laravel::test]
async fn an_install_whose_domain_is_refused_leaves_nothing_behind(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let _http = cloudflare_with_example_com().await?;
    let vps = server_at("vps", "10.213.7.1", "203.0.113.10").await?;
    let home = server("home", Some("10.213.7.2")).await?;
    let proxy = create!(Proxy { server: &vps }).await?;
    create!(ServiceDomain {
        target_host: Some("192.0.2.1"),
        proxy: &proxy,
        hostname: "status.example.com",
        protocol: "http",
        scope: "public",
        port: 80,
        public_port: 443,
    })
    .await?;
    let post = async |path: &str, hostname: &str| {
        app.post(path)
            .with_cookies_from(&session)
            .from("/apps")
            .form([
                ("server", home.uuid.to_string()),
                ("hostname", hostname.to_owned()),
                ("name", "Egor".to_owned()),
                ("username", "egor".to_owned()),
                ("email", "egor@example.test".to_owned()),
                ("password", "long enough one".to_owned()),
                ("password_confirmation", "long enough one".to_owned()),
            ])
            .await
    };

    for (path, corrected) in [
        ("/apps/forgejo/installs", "git.example.com"),
        ("/sso", "auth.example.com"),
    ] {
        let before = Service::query().count().await?;
        for hostname in ["Status.example.com.", "app.lan", "app.internal", "app.something.com"] {
            post(path, hostname)
                .await
                .assert_redirect_back_with_errors(&["hostname"]);
            assert_eq!(Service::query().count().await?, before, "{path} {hostname}");
            assert_eq!(AppInstall::query().count().await?, before, "{path} {hostname}");
        }
        post(path, corrected).await.assert_redirect().assert_valid(&[]);
        assert_eq!(Service::query().count().await?, before + 1, "{path}");
    }

    Ok(())
}

#[laravel::test]
async fn a_deploy_leaves_a_compose_file_somebody_wrote_alone(app: Application) -> laravel::Result<()> {
    let home = server("home", Some("10.213.7.3")).await?;
    let mut mine = handmade("mygit", "codeberg.org/forgejo/forgejo:17.0", &home).await?;
    let compose = "services:\n  git:\n    image: codeberg.org/forgejo/forgejo:17.0\n    ports: ['${BIND_IP}:3000:3000']\n    \
                   volumes: ['mydata:/data']\nvolumes:\n  mydata:\n";
    update!(mine {
        compose,
        env: Some("BIND_IP=0.0.0.0\nPORT=3000\n".to_owned()),
    })
    .await?;

    let report = app::support::catalog::keep_current(&mut mine).await?;

    assert_eq!(mine.compose, compose);
    assert_eq!(report.as_deref(), Some("▸ Updated BIND_IP=10.213.7.3"));
    assert!(
        !mine.variables().contains_key("HUB_HOST"),
        "nothing in the file reads it"
    );
    assert_eq!(app::support::catalog::keep_current(&mut mine).await?, None);
    drop(app);

    Ok(())
}

#[laravel::test]
async fn an_app_added_to_an_install_does_not_hide_the_first(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home", Some("10.213.7.2")).await?;
    let install = async |key: &str| {
        app.post(format!("/apps/{key}/installs"))
            .with_cookies_from(&session)
            .from("/apps")
            .form([("server", home.uuid.to_string())])
            .await
    };
    install("grafana").await.assert_redirect().assert_valid(&[]);
    let mut service = Service::query().first().await?.expect("installed");
    let compose = service.compose.replacen(
        "services:\n",
        "services:\n    git:\n        image: codeberg.org/forgejo/forgejo:17.0\n",
        1,
    );
    update!(service {
        compose: compose.clone()
    })
    .await?;

    install("grafana").await.assert_redirect_back_with_errors(&["server"]);
    install("forgejo").await.assert_redirect_back_with_errors(&["server"]);
    app.assert_database_count("services", 1).await;
    app.assert_database_count("app_installs", 1).await;
    app.get("/apps")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .has_count("catalog.0.installs", 1)
        .equals("catalog.0.installs.0.managed", false)
        .has_count("catalog.3.installs", 1)
        .equals("catalog.3.installs.0.managed", true);

    app::support::catalog::keep_current(&mut service).await?;
    assert_eq!(service.compose, compose, "still the file with both");

    Ok(())
}

#[laravel::test]
async fn an_image_only_named_like_an_app_is_not_that_app(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home", Some("10.213.7.2")).await?;
    handmade("Renderer", "docker.io/grafana/grafana-image-renderer:4.0.0", &home).await?;

    app.get("/sso")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .has_count("connections", 1)
        .equals("connections.0.target", "panel");
    app.post("/apps/grafana/installs")
        .with_cookies_from(&session)
        .from("/apps")
        .form([("server", home.uuid.to_string())])
        .await
        .assert_redirect()
        .assert_valid(&[]);
    app.assert_database_count("app_installs", 1).await;

    Ok(())
}

#[laravel::test]
async fn a_server_whose_engine_failed_its_check_is_refused(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let mut home = server("home", Some("10.213.7.2")).await?;
    let failing = async |home: &mut Server, key: &str, detail: &str| {
        update!(home {
            status: "needs-attention",
            preflight: Some(
                serde_json::json!({
                    "hostname": null, "user": null, "uid": null, "os_id": null,
                    "checks": [{ "key": key, "status": "fail", "detail": detail, "hint": null }],
                })
                .to_string()
            ),
        })
        .await
    };
    let uuid = home.uuid.to_string();
    let install = async || {
        app.post("/apps/grafana/installs")
            .with_cookies_from(&session)
            .from("/apps")
            .form([("server", uuid.clone())])
            .await
    };

    failing(&mut home, "podman", "Podman is not installed").await?;
    install().await.assert_redirect_back().assert_invalid_messages(&[(
        "server",
        "home failed its last check: Podman is not installed. Fix that and check it again on its server page.",
    )]);
    app.assert_database_count("services", 0).await;

    // Containers run without what this one is about.
    failing(&mut home, "os", "no /etc/os-release").await?;
    install().await.assert_redirect().assert_valid(&[]);

    Ok(())
}

#[laravel::test]
async fn an_app_of_several_containers_needs_a_server_where_they_find_each_other(
    app: Application,
) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let mut vps = server("vps", Some("10.213.7.2")).await?;
    let checked = async |server: &mut Server, status: &str| {
        update!(server {
            status: "ready",
            preflight: Some(
                serde_json::json!({
                    "hostname": null, "user": null, "uid": null, "os_id": null,
                    "checks": [{
                        "key": "names", "status": status, "hint": format!("Install dnsname.{}", hub_ops::setup::OLD_NETWORKS_STAY),
                        "detail": "containers can't find each other by name: dnsname is not installed",
                    }],
                })
                .to_string()
            ),
        })
        .await
    };
    let reasons = async || {
        let page = app.get("/apps").with_cookies_from(&session).await;
        let page = json!(page.assert_inertia().page());
        let catalog = page["props"]["catalog"].as_array().unwrap().clone();
        let of = |app: &serde_json::Value| {
            let hosts = app["hosts"].as_array().unwrap();
            let host = hosts.iter().find(|host| host["name"] == "vps").unwrap();
            (
                app["key"].as_str().unwrap().to_owned(),
                host["reason"].as_str().map(str::to_owned),
            )
        };
        catalog.iter().map(of).collect::<std::collections::BTreeMap<_, _>>()
    };
    let why = |name: &str| {
        format!(
            "{name} is several containers, and on vps containers can't find each other by name: dnsname is not \
             installed. Install dnsname. Then check it again on its server page."
        )
    };

    checked(&mut vps, "warn").await?;
    let found = reasons().await;
    for (key, name) in [
        ("forgejo", "Forgejo"),
        ("authentik", "Authentik"),
        ("grafana", "Grafana"),
    ] {
        assert_eq!(found[key], Some(why(name)));
    }
    assert_eq!(found["t3code"], None, "it is one container");
    app.post("/apps/grafana/installs")
        .with_cookies_from(&session)
        .from("/apps")
        .form([("server", vps.uuid.to_string())])
        .await
        .assert_redirect_back()
        .assert_invalid_messages(&[("server", why("Grafana").as_str())]);
    app.assert_database_count("services", 0).await;

    // Single sign-on names the machines itself, and those with one problem share its words.
    server("nas", None).await?;
    let mut twin = server("twin", Some("10.213.7.4")).await?;
    checked(&mut twin, "warn").await?;
    let page = app.get("/sso").with_cookies_from(&session).await;
    let page = json!(page.assert_inertia().page());
    let problem = |name: &str| {
        let hosts = page["props"]["hosts"].as_array().unwrap();
        hosts.iter().find(|host| host["name"] == name).unwrap()["problem"].clone()
    };
    assert_eq!(
        problem("vps"),
        "Authentik is several containers, and containers can't find each other by name: dnsname is not installed. \
         Install dnsname. Then check it again on its server page."
    );
    assert_eq!(problem("twin"), problem("vps"));
    assert_eq!(
        problem("nas"),
        "Not in the WireGuard network yet. Connect it on its server page first."
    );

    // The hub's own machine is no other.
    update!(vps { local: true }).await?;
    assert_eq!(reasons().await["authentik"], Some(why("Authentik")));

    checked(&mut vps, "ok").await?;
    assert_eq!(reasons().await["authentik"], None);

    Ok(())
}

#[laravel::test]
async fn a_server_checked_before_names_were_is_offered_with_advice(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let mut vps = server("vps", Some("10.213.7.2")).await?;
    let host_of = async |key: &str| {
        let page = app.get("/apps").with_cookies_from(&session).await;
        let page = json!(page.assert_inertia().page());
        let catalog = page["props"]["catalog"].as_array().unwrap();
        let app = catalog.iter().find(|app| app["key"] == key).unwrap();
        let hosts = app["hosts"].as_array().unwrap();
        hosts.iter().find(|host| host["name"] == "vps").unwrap().clone()
    };
    let checked = async |server: &mut Server, podman: &str, names: bool| {
        let mut checks = vec![json!({ "key": "podman", "status": "ok", "detail": podman, "hint": null })];
        if names {
            checks.push(json!({ "key": "names", "status": "ok", "detail": "", "hint": null }));
        }
        let report = json!({ "hostname": null, "user": null, "uid": null, "os_id": null, "checks": checks });
        update!(server {
            status: "ready",
            preflight: Some(report.to_string())
        })
        .await
    };

    checked(&mut vps, "podman version 4.9.3", false).await?;
    let host = host_of("grafana").await;
    assert_eq!(host["reason"], json!(null), "an old check refuses nothing");
    assert!(
        host["note"]
            .as_str()
            .unwrap()
            .starts_with("Check it on its server page first")
    );
    assert_eq!(host_of("t3code").await["note"], json!(null), "it is one container");
    let page = app.get("/sso").with_cookies_from(&session).await;
    let page = json!(page.assert_inertia().page());
    assert_eq!(page["props"]["hosts"][1]["note"], host["note"]);

    checked(&mut vps, "podman version 4.9.3", true).await?;
    assert_eq!(host_of("grafana").await["note"], json!(null));

    // It never answers, so another check would change nothing.
    for silent in [
        "podman version 3.4.4",
        "Podman 4.3 can't change how a container restarts; 5.1 can.",
    ] {
        checked(&mut vps, silent, false).await?;
        assert_eq!(host_of("grafana").await["note"], json!(null), "{silent}");
    }

    update!(vps { runtime: "docker" }).await?;
    checked(&mut vps, "podman version 4.9.3", false).await?;
    assert_eq!(host_of("grafana").await["note"], json!(null));

    Ok(())
}

/// An outpost runs another image than its core, so only the hub's record tells it.
#[laravel::test]
async fn an_outpost_is_listed_by_its_record_and_takes_no_place(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home", Some("10.213.7.2")).await?;
    let vps = server("vps", Some("10.213.7.1")).await?;
    let outpost = handmade("Outpost", "ghcr.io/goauthentik/proxy:2026.11.0", &vps).await?;
    let mut record = create!(AppInstall {
        service: &outpost,
        app_key: "authentik",
        role: InstallRole::Outpost,
    })
    .await?;
    let shown = async || {
        app.get("/apps")
            .with_cookies_from(&session)
            .await
            .assert_ok()
            .assert_inertia()
            .has_count("catalog.2.installs", 1)
            .equals("catalog.2.installs.0.role", "outpost")
            .equals("catalog.2.installs.0.sign_in.state", "failed")
            .equals("catalog.2.blocked", serde_json::Value::Null);
    };
    shown().await;
    app.assert_database_count("authentik_setups", 0).await;

    let core = handmade("Authentik", "ghcr.io/goauthentik/server:2026.11.0", &home).await?;
    let core = create!(AppInstall {
        service: &core,
        app_key: "authentik",
        role: InstallRole::Core,
        singleton_key: Some("authentik"),
    })
    .await?;
    update!(record {
        parent_id: Some(core.id)
    })
    .await?;
    app.get("/apps")
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("catalog.2.installs", 2)
        .equals("catalog.2.installs.0.sign_in.state", "wired")
        .equals("catalog.2.installs.0.sign_in.through", "Authentik");

    Ok(())
}

/// On a database file of its own, where every request has its own connection.
fn app_with_connections() -> Application {
    static FILES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let number = FILES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let file = format!("{}/catalog-{number}.sqlite", env!("CARGO_TARGET_TMPDIR"));
    for left_over in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{file}{left_over}"));
    }

    app::testing::without_refresh()
        .with_envs([
            ("DB_CONNECTION", "sqlite"),
            ("DATABASE_URL", &format!("sqlite://{file}?mode=rwc&journal_mode=wal")),
        ])
        .create()
}

/// SQLite fails a transaction that read before another one wrote, which must not end in an error page.
#[laravel::test(app = app_with_connections)]
async fn installs_that_lose_a_race_say_why(app: Application) -> laravel::Result<()> {
    app.command("migrate").await.assert_successful();
    // Refusals are flashed, so each request needs a session of its own.
    let sessions = [unlocked(&app).await?, sign_in(&app).await, sign_in(&app).await];
    let home = server("home", Some("10.213.7.2")).await?;
    let agents = format!("/ai/servers/{}/instance", home.uuid);

    for _ in 0..5 {
        for (path, reason) in [
            ("/apps/forgejo/installs", Some("Forgejo already runs on home")),
            ("/apps/grafana/installs", Some("Grafana already runs on home")),
            ("/sso", Some("Authentik already runs on home")),
            ("/apps/t3code/installs", Some("home already has T3 Code.")),
            (agents.as_str(), None),
        ] {
            let post = |session: &TestResponse| {
                app.post(path).with_cookies_from(session).from("/apps").form([
                    ("server", home.uuid.to_string()),
                    ("name", "Egor".to_owned()),
                    ("username", "egor".to_owned()),
                    ("email", "egor@example.test".to_owned()),
                    ("password", "long enough one".to_owned()),
                    ("password_confirmation", "long enough one".to_owned()),
                ])
            };
            let [one, two, three] = &sessions;
            let (first, second, third) = tokio::join!(post(one), post(two), post(three));

            let mut refused = 0;
            for (answer, session) in [first, second, third].iter().zip(&sessions) {
                answer.assert_redirect();
                let page = app.get("/apps").with_cookies_from(session).await;
                let page = serde_json::json!(page.assert_inertia().page());
                let error = page["props"]["errors"]["server"].as_str().unwrap_or_default();
                refused += usize::from(reason.is_some_and(|reason| error.starts_with(reason)));
            }
            assert!(reason.is_none() || refused == 2, "{path}: {refused} were told why");
            assert_eq!(Service::query().count().await?, 1, "{path}");
            idle().await?;
            Service::query().delete().await?;
        }
    }

    Ok(())
}

/// Forgejo and Grafana both want port 3000, and either is saved only at the end of its install.
async fn installs_at_once_get_ports_of_their_own(app: &Application) -> laravel::Result<()> {
    app.command("migrate --force").await.assert_successful();
    let sessions = [unlocked(app).await?, sign_in(app).await];
    let home = server("home", Some("10.213.7.2")).await?;
    let post = |session: &TestResponse, key: &str| {
        app.post(format!("/apps/{key}/installs"))
            .with_cookies_from(session)
            .from("/apps")
            .form([
                ("server", home.uuid.to_string()),
                ("name", "Egor".to_owned()),
                ("username", "egor".to_owned()),
                ("email", "egor@example.test".to_owned()),
                ("password", "long enough one".to_owned()),
                ("password_confirmation", "long enough one".to_owned()),
            ])
    };

    for round in 0..5 {
        let (first, second) = tokio::join!(post(&sessions[0], "forgejo"), post(&sessions[1], "grafana"));
        first.assert_redirect();
        second.assert_redirect();
        let mut ports: Vec<String> = Service::query()
            .get()
            .await?
            .iter()
            .map(|service| service.variables()["PORT"].clone())
            .collect();
        ports.sort();
        assert_eq!(ports, ["3000", "3001"], "round {round}");
        idle().await?;
        Service::query().delete().await?;
    }

    Ok(())
}

#[laravel::test(app = app_with_connections)]
async fn two_apps_installed_at_once_get_ports_of_their_own(app: Application) -> laravel::Result<()> {
    installs_at_once_get_ports_of_their_own(&app).await
}

fn app_on_mariadb() -> Application {
    let url = std::env::var("RIZZY_TEST_MARIADB").expect("RIZZY_TEST_MARIADB is mariadb://user:password@host:port/db");

    app::testing::without_refresh()
        .with_envs([("DB_CONNECTION", "mariadb"), ("DATABASE_URL", &url)])
        .create()
}

/// Needs an empty database: `RIZZY_TEST_MARIADB=mariadb://… cargo test --test catalog -- --ignored`.
#[laravel::test(app = app_on_mariadb)]
#[ignore = "needs a MariaDB"]
async fn two_apps_installed_at_once_get_ports_of_their_own_on_mariadb(app: Application) -> laravel::Result<()> {
    installs_at_once_get_ports_of_their_own(&app).await
}

/// The environment as the service page shows it, and its seal.
async fn shown_env(app: &Application, session: &TestResponse, service: &Service) -> (String, String) {
    let page = app
        .get(format!("/services/{}", service.uuid))
        .with_cookies_from(session)
        .await;
    let page = serde_json::json!(page.assert_inertia().page());
    let prop = |name: &str| {
        page["props"][name]
            .as_str()
            .unwrap_or_else(|| panic!("{name}: {page}"))
            .to_owned()
    };

    (prop("env"), prop("env_opened"))
}

/// Installs an app and waits until its first deploy is over.
async fn installed(app: &Application, session: &TestResponse, key: &str) -> laravel::Result<Service> {
    let home = server("home", Some("10.213.7.2")).await?;
    app.post(format!("/apps/{key}/installs"))
        .with_cookies_from(session)
        .form([("server", home.uuid.to_string())])
        .await
        .assert_redirect();
    idle().await?;

    Ok(Service::query().first().await?.expect("installed"))
}

#[laravel::test]
async fn saving_a_page_from_before_the_admin_was_made_keeps_its_password(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let mut service = installed(&app, &session, "forgejo").await?;
    let path = format!("/services/{}", service.uuid);
    let save = async |env: String, opened: String, compose: &str| {
        app.put(&path)
            .with_cookies_from(&session)
            .from(&path)
            .form([("compose", compose.to_owned()), ("env", env), ("env_opened", opened)])
            .await
    };
    let (env, opened) = shown_env(&app, &session, &service).await;
    assert!(!opened.contains("DB_PASSWORD"), "it is sealed");

    // What the deploy does once Forgejo answers, minutes after the page was opened.
    update!(service {
        env: Some(format!("{env}ADMIN_PASSWORD=made-by-forgejo\n"))
    })
    .await?;
    let compose = service.compose.replace("forgejo:17.0", "forgejo:17.0.4");
    let answer = save(env.replace("SSH_PORT=2222", "SSH_PORT=2223"), opened, &compose).await;

    answer.assert_redirect().assert_valid(&[]);
    service.refresh().await?;
    assert_eq!(service.compose.trim(), compose.trim());
    assert_eq!(service.variables()["ADMIN_PASSWORD"], "made-by-forgejo");
    assert_eq!(service.variables()["SSH_PORT"], "2223");
    let page = app.get(&path).with_cookies_from(&session).await;
    let page = serde_json::json!(page.assert_inertia().page()).to_string();
    assert!(page.contains("kept that way: ADMIN_PASSWORD."), "{page}");

    // Whoever saw the password may take it out.
    let (env, opened) = shown_env(&app, &session, &service).await;
    save(env.replace("ADMIN_PASSWORD=made-by-forgejo", ""), opened, &compose)
        .await
        .assert_redirect()
        .assert_valid(&[]);
    service.refresh().await?;
    assert!(!service.variables().contains_key("ADMIN_PASSWORD"));

    Ok(())
}

#[laravel::test]
async fn a_service_page_is_followed_until_forgejos_admin_is_made(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home", Some("10.213.7.2")).await?;
    let mut service = handmade("Git", "codeberg.org/forgejo/forgejo:17.0", &home).await?;
    create!(Deployment {
        service: &service,
        action: "deploy",
        status: "succeeded",
        heartbeat_at: laravel::now(),
    })
    .await?;

    for (env, finishing) in [
        ("PORT=3000\n", false),
        ("ADMIN_USERNAME=egor\nADMIN_EMAIL=egor@example.test\n", true),
        (
            "ADMIN_USERNAME=egor\nADMIN_EMAIL=egor@example.test\nADMIN_PASSWORD=x\n",
            false,
        ),
    ] {
        update!(service {
            env: Some(env.to_owned())
        })
        .await?;
        app.get(format!("/services/{}", service.uuid))
            .with_cookies_from(&session)
            .await
            .assert_inertia()
            .equals("activity.finishing", finishing);
    }

    Ok(())
}

#[laravel::test]
async fn an_open_forgejo_is_never_called_closed(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home", Some("10.213.7.2")).await?;
    let forgejo = app::support::catalog::find("forgejo").expect("in the catalog");
    let own = "The hub made no account in this copy. Sign in with the one you set up in it yourself.";
    let shown = async |expected: &[(&str, serde_json::Value)]| {
        let response = app.get("/apps/forgejo").with_cookies_from(&session).await;
        let page = response.assert_ok().assert_inertia();
        for (path, value) in expected {
            page.equals(path, value.clone());
        }
    };
    shown(&[("app.first_login", forgejo.first_login.into())]).await;

    let mut service = handmade("Git", "codeberg.org/forgejo/forgejo:17.0", &home).await?;
    shown(&[
        ("app.first_login", own.into()),
        ("app.installs.0.open_registration.certain", false.into()),
        ("app.installs.0.open_registration.place", "compose".into()),
    ])
    .await;

    // As the catalog installed it before the hub made its admin.
    let old = "BIND_IP=10.213.7.2\nPORT=3000\nSSH_PORT=2222\nROOT_URL=http://10.213.7.2:3000/\n\
               HUB_HOST=hub.test\nDB_PASSWORD=x\nSECRET_KEY=y\n";
    update!(service {
        compose: forgejo.compose,
        env: Some(old.to_owned()),
    })
    .await?;
    shown(&[
        ("app.first_login", own.into()),
        ("app.installs.0.open_registration.certain", true.into()),
        (
            "app.installs.0.open_registration.setting",
            "DISABLE_REGISTRATION=true".into(),
        ),
        ("app.installs.0.open_registration.place", "environment".into()),
    ])
    .await;

    update!(service {
        env: Some(format!("{old}DISABLE_REGISTRATION=true\n"))
    })
    .await?;
    shown(&[("app.installs.0.open_registration", serde_json::Value::Null)]).await;

    Ok(())
}

fn without(text: &str, word: &str) -> String {
    text.lines()
        .filter(|line| !line.contains(word))
        .map(|line| format!("{line}\n"))
        .collect()
}

#[laravel::test]
async fn a_deploy_says_what_an_edited_install_goes_without(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let mut service = installed(&app, &session, "forgejo").await?;
    let compose = without(&service.compose, "ALLOWED_HOST_LIST").replace("forgejo:17.0", "forgejo:17.0.4");
    let env = without(service.env.as_deref().expect("its variables"), "HUB_HOST");
    update!(service {
        compose: compose.clone(),
        env: Some(env),
    })
    .await?;

    let report = app::support::catalog::keep_current(&mut service)
        .await?
        .expect("a line");

    assert_eq!(service.compose, compose);
    assert!(report.starts_with("! Its Compose file was edited"), "{report}");
    assert!(report.contains("doesn't use HUB_HOST."), "{report}");
    let line = "FORGEJO__webhook__ALLOWED_HOST_LIST: external,${HUB_HOST}";
    assert!(report.ends_with(&format!("\n    {line}")), "{report}");

    // Once the line is in, the hub fills it again.
    let environment = "        environment:\n            USER_UID";
    let mended = compose.replace(
        environment,
        &environment.replace("USER_UID", &format!("{line}\n            USER_UID")),
    );
    update!(service { compose: mended }).await?;
    let report = app::support::catalog::keep_current(&mut service)
        .await?
        .expect("a line");
    assert!(report.starts_with("▸ Updated HUB_HOST="), "{report}");
    assert_eq!(app::support::catalog::keep_current(&mut service).await?, None);

    Ok(())
}

#[laravel::test]
async fn a_deploy_says_that_an_edited_older_grafana_has_no_loki(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let mut service = installed(&app, &session, "grafana").await?;
    let env = without(service.env.as_deref().expect("its variables"), "LOKI_PORT");
    update!(service {
        compose: format!("# mine\n{}", include_str!("fixtures/grafana-before-loki.yml")),
        env: Some(env),
    })
    .await?;

    let report = app::support::catalog::keep_current(&mut service)
        .await?
        .expect("a line");

    assert!(report.contains("doesn't use LOKI_PORT."), "{report}");

    Ok(())
}

#[laravel::test]
async fn garage_goes_once_on_each_podman_server_that_is_set_up(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let mut nas = server("nas", Some("10.213.7.2")).await?;
    let install = |server: String| {
        app.post("/apps/garage/installs")
            .with_cookies_from(&session)
            .from("/apps/garage")
            .form([
                ("server", server),
                ("name", "s3".to_owned()),
                ("port", "3900".to_owned()),
                ("bucket", "backups".to_owned()),
            ])
    };

    install("local".to_owned())
        .await
        .assert_invalid_messages(&[("server", "Add this machine")]);
    install(nas.uuid.to_string())
        .await
        .assert_invalid_messages(&[("server", "isn't set up yet")]);
    update!(nas { status: "ready" }).await?;
    // Nothing listens there, so the answer is SSH's refusal at once...
    install(nas.uuid.to_string())
        .await
        .assert_redirect_back_with_errors(&["server"]);
    update!(nas { runtime: "docker" }).await?;
    install(nas.uuid.to_string())
        .await
        .assert_invalid_messages(&[("server", "nas runs Docker")]);
    app.assert_database_count("s3_destinations", 0).await;

    update!(nas { runtime: "podman" }).await?;
    create!(S3Destination {
        name: "s3 on nas",
        endpoint: "http://10.213.7.2:3900",
        region: "garage",
        bucket: "backups",
        access_key: "GK1",
        secret_key: "secret",
        status: "ok",
        server_id: Some(nas.id),
    })
    .await?;
    install(nas.uuid.to_string())
        .await
        .assert_invalid_messages(&[("server", "Garage is already on nas")]);
    app.assert_database_count("services", 0).await;

    app.get("/apps/garage")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .component("Apps/Show")
        .equals("app.topology", "per_server")
        .has_count("app.installs", 1)
        .equals("app.installs.0.name", "s3 on nas")
        .equals("app.installs.0.status", "running")
        .equals("app.installs.0.page", "/s3")
        .equals("app.installs.0.host.name", "nas")
        .equals("app.hosts.1.reason", "Garage is already on it.");

    Ok(())
}
