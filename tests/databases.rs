use app::config::hub::Hub;
use app::models::{AppInstall, Database, InstallRole, Project, Server, Service, User};
use app::support::databases::{self, links};
use app::support::health_watch;
use hub_ops::Engine;
use hub_ops::host::{ContainerSample, Sample};
use laravel::http::client;
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

const COMPOSE: &str = "services:\n  web:\n    image: docker.io/library/nginx:1.27\n    environment:\n      DATABASE_URL: ${DB_MAIN_URL}\n  db:\n    image: docker.io/library/postgres:16\n    volumes: ['pg:/var/lib/postgresql/data']\nvolumes:\n  pg:\n";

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

async fn server(name: &str, wg_address: Option<&str>) -> laravel::Result<Server> {
    let mut server = create!(Server {
        name: name,
        host: "10.0.0.5",
        username: "podman",
        public_key: "",
    })
    .await?;
    update!(server {
        wg_address: wg_address.map(str::to_owned)
    })
    .await?;
    Ok(server)
}

async fn database(project: &Project, server_id: Option<u64>, port: i64) -> laravel::Result<Database> {
    create!(Database {
        project: project,
        server_id,
        service_id: None,
        name: "main",
        engine: "mariadb",
        version: Some("11.8".to_owned()),
        container: "main-db-abc123",
        port,
        database_name: Some("main".to_owned()),
        username: Some("main".to_owned()),
        password: Some("0123456789abcdef0123".to_owned()),
        root_password: Some("fedcba98765432100123".to_owned()),
        log: None,
        runner: None,
    })
    .await
}

async fn service(project: &Project, server_id: Option<u64>) -> laravel::Result<Service> {
    create!(Service {
        project: project,
        server_id,
        name: "Blog",
        app_name: "blog-abc123",
        compose: COMPOSE,
    })
    .await
}

#[laravel::test]
async fn standalone_databases_are_no_longer_created_but_old_ones_still_open(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let project = create!(Project { name: "Lab" }).await?;
    let old = database(&project, None, 3306).await?;

    let response = app
        .post(format!("/projects/{}/databases", project.uuid))
        .with_cookies_from(&session)
        .form([("name", "main"), ("engine", "postgres"), ("server", "local")])
        .await;
    assert!(response.status().is_client_error());
    app.get(format!("/databases/{}", old.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok();
    app.get(format!("/projects/{}", project.uuid))
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .has_count("databases", 1);

    Ok(())
}

#[laravel::test]
async fn databases_on_one_server_get_their_own_wireguard_ports(_app: Application) -> laravel::Result<()> {
    let project = create!(Project { name: "Lab" }).await?;
    let nas = server("nas", Some("10.213.7.2")).await?;

    assert_eq!(databases::free_port(Engine::MariaDb, Some(nas.id)).await?, 3306);
    database(&project, Some(nas.id), 3306).await?;
    assert_eq!(databases::free_port(Engine::MariaDb, Some(nas.id)).await?, 3307);
    assert_eq!(databases::free_port(Engine::MariaDb, None).await?, 3306);

    Ok(())
}

#[laravel::test]
async fn services_on_the_same_machine_reach_a_database_by_name(_app: Application) -> laravel::Result<()> {
    let project = create!(Project { name: "Lab" }).await?;
    let database = database(&project, None, 0).await?;
    let service = service(&project, None).await?;

    let stack = links(&service).await?.stack(&service)?;
    let web = stack.services.iter().find(|s| s.name == "web").unwrap();

    assert_eq!(stack.shared_networks, [Database::network_for(project.id)]);
    assert!(web.env.contains(&(
        "DATABASE_URL".to_owned(),
        format!("mysql://main:0123456789abcdef0123@{}:3306/main", database.container)
    )));

    Ok(())
}

#[laravel::test]
async fn services_elsewhere_reach_a_database_over_wireguard(_app: Application) -> laravel::Result<()> {
    let project = create!(Project { name: "Lab" }).await?;
    let nas = server("nas", Some("10.213.7.2")).await?;
    let vps = server("vps", Some("10.213.7.3")).await?;
    database(&project, Some(nas.id), 3307).await?;
    let service = service(&project, Some(vps.id)).await?;

    let links = links(&service).await?;

    assert_eq!(links.variables["DB_MAIN_HOST"], "10.213.7.2");
    assert_eq!(links.variables["DB_MAIN_PORT"], "3307");
    assert!(links.networks.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_database_on_the_hub_machine_is_not_offered_to_remote_services(_app: Application) -> laravel::Result<()> {
    let project = create!(Project { name: "Lab" }).await?;
    let vps = server("vps", Some("10.213.7.3")).await?;
    database(&project, None, 0).await?;
    let service = service(&project, Some(vps.id)).await?;

    let links = links(&service).await?;

    assert!(!links.variables.contains_key("DB_MAIN_HOST"));
    assert!(links.warnings.iter().any(|w| w.contains("DB_MAIN_*")));

    Ok(())
}

#[laravel::test]
async fn a_database_on_the_hub_machine_is_offered_once_that_machine_joined(_app: Application) -> laravel::Result<()> {
    let project = create!(Project { name: "Lab" }).await?;
    let vps = server("vps", Some("10.213.7.3")).await?;
    let mut hub = server("hub", Some("10.213.7.5")).await?;
    update!(hub { local: true }).await?;
    database(&project, None, 3306).await?;
    let remote = service(&project, Some(vps.id)).await?;

    let links = links(&remote).await?;

    assert_eq!(links.variables["DB_MAIN_HOST"], "10.213.7.5");
    assert_eq!(links.variables["DB_MAIN_PORT"], "3306");
    assert!(links.networks.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_database_in_a_compose_file_can_be_adopted_without_changing_it(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let project = create!(Project { name: "Lab" }).await?;
    let service = service(&project, None).await?;
    let path = format!("/services/{}", service.uuid);

    app.get(&path)
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("detected", 1)
        .equals("detected.0.image", "docker.io/library/postgres:16")
        .equals("detected.0.container", "blog-abc123-db")
        .equals("detected.0.database", Option::<String>::None);

    app.post(format!("{path}/databases"))
        .with_cookies_from(&session)
        .from(&path)
        .form([("name", "web")])
        .await
        .assert_redirect_back_with_errors(&["name"]);

    app.post(format!("{path}/databases"))
        .with_cookies_from(&session)
        .from(&path)
        .form([("name", "db")])
        .await
        .assert_redirect();

    let adopted = Database::query().first().await?.expect("adopted");
    assert_eq!(adopted.service_id, Some(service.id));
    assert_eq!(adopted.container, "blog-abc123-db");
    assert_eq!(adopted.kind(), Some(Engine::Postgres));
    assert_eq!(adopted.version.as_deref(), Some("16"));
    assert!(!adopted.is_managed());
    assert_eq!(Service::find_or_fail(service.id).await?.compose, COMPOSE);

    // Its page draws the service it is in as every other page does.
    create!(AppInstall {
        app_key: "grafana",
        role: InstallRole::Instance,
        service_id: service.id,
    })
    .await?;
    app.get(format!("/databases/{}", adopted.uuid))
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals("service.name", service.name.as_str())
        .equals("service.icon", Option::<String>::None)
        .equals("app_icon", "brand:grafana");

    app.delete(format!("/databases/{}", adopted.uuid))
        .with_cookies_from(&session)
        .await
        .assert_redirect();
    assert!(Database::query().first().await?.is_none());

    Ok(())
}

#[laravel::test]
async fn a_project_with_a_database_is_not_deleted(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let project = create!(Project { name: "Lab" }).await?;
    database(&project, None, 0).await?;

    app.delete(format!("/projects/{}", project.uuid))
        .with_cookies_from(&session)
        .from(&format!("/projects/{}", project.uuid))
        .await
        .assert_redirect();

    assert!(Project::find(project.id).await?.is_some());

    Ok(())
}

#[laravel::test]
async fn an_operation_cut_off_by_a_restart_stops_blocking_the_database(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let project = create!(Project { name: "Lab" }).await?;
    let mut database = database(&project, None, 0).await?;
    update!(database {
        status: "deploying",
        runner: Some("an-earlier-hub".to_owned()),
        heartbeat_at: laravel::now().timestamp() - 3.minutes(),
    })
    .await?;

    app.get(format!("/databases/{}", database.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("last_operation.status", "failed");

    assert_eq!(Database::find_or_fail(database.id).await?.status, "failed");

    Ok(())
}

#[laravel::test]
async fn adding_a_database_drafts_the_file_and_saving_adopts_it(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("registry-1.docker.io/*", serde_json::json!({ "tags": ["18", "18.1"] }));
    let session = unlocked(&app).await?;
    let project = create!(Project { name: "Lab" }).await?;
    let service = create!(Service {
        project: &project,
        name: "Wiki",
        app_name: "wiki-abc123",
        compose: "services:\n  web:\n    image: docker.io/library/nginx:1.27\n",
    })
    .await?;
    let path = format!("/services/{}", service.uuid);

    let draft: serde_json::Value = app
        .post(format!("{path}/database-drafts"))
        .with_cookies_from(&session)
        .json(serde_json::json!({
            "engine": "postgres",
            "app": "web",
            "compose": service.compose,
            "env": "TZ=UTC\n",
        }))
        .await
        .assert_ok()
        .json();
    assert_eq!(draft["error"], serde_json::Value::Null);
    assert_eq!(draft["service"], "db");
    assert_eq!(draft["url_variable"], "DATABASE_URL");
    assert!(draft["compose"].as_str().unwrap().contains("library/postgres:18.1\n"));
    let env = draft["env"].as_str().unwrap();
    assert!(env.starts_with("TZ=UTC\nDB_NAME=app\nDB_USER=app\nDB_PASSWORD="));
    app.assert_database_count("databases", 0).await;

    app.put(&path)
        .with_cookies_from(&session)
        .from(&path)
        .form([("compose", draft["compose"].as_str().unwrap()), ("env", env)])
        .await
        .assert_redirect();
    let adopted = Database::query().first().await?.expect("adopted on save");
    assert_eq!(adopted.container, "wiki-abc123-db");

    app.delete(format!("/databases/{}", adopted.uuid))
        .with_cookies_from(&session)
        .await
        .assert_redirect();
    app.put(&path)
        .with_cookies_from(&session)
        .from(&path)
        .form([("compose", draft["compose"].as_str().unwrap()), ("env", env)])
        .await
        .assert_redirect();
    app.assert_database_count("databases", 0).await;
    let service = Service::find_or_fail(service.id).await?;
    assert_eq!(service.unmanaged_databases.0, ["db"]);

    Ok(())
}

#[laravel::test]
async fn a_repository_compose_file_is_not_drafted(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let project = create!(Project { name: "Lab" }).await?;
    let mut service = service(&project, None).await?;
    update!(service {
        repository: Some("egor/wiki".to_owned()),
        branch: Some("main".to_owned()),
        compose_path: Some("compose.yml".to_owned())
    })
    .await?;

    let draft: serde_json::Value = app
        .post(format!("/services/{}/database-drafts", service.uuid))
        .with_cookies_from(&session)
        .json(serde_json::json!({ "engine": "postgres", "compose": COMPOSE }))
        .await
        .assert_ok()
        .json();
    assert!(draft["error"].as_str().unwrap().contains("repository"));

    Ok(())
}

#[laravel::test]
async fn an_empty_service_can_start_with_a_database(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("*", client::failed_connection());
    let session = unlocked(&app).await?;
    let project = create!(Project { name: "Lab" }).await?;
    let service = service(&project, None).await?;

    let draft: serde_json::Value = app
        .post(format!("/services/{}/database-drafts", service.uuid))
        .with_cookies_from(&session)
        .json(serde_json::json!({ "engine": "valkey", "compose": "" }))
        .await
        .assert_ok()
        .json();

    assert_eq!(draft["error"], serde_json::Value::Null);
    assert!(
        draft["compose"]
            .as_str()
            .unwrap()
            .contains("docker.io/valkey/valkey:9.2.2\n")
    );
    assert_eq!(draft["note"], "The registry didn't answer, so 9.2.2 was used.");
    assert_eq!(draft["generated"], true);

    let refused: serde_json::Value = app
        .post(format!("/services/{}/database-drafts", service.uuid))
        .with_cookies_from(&session)
        .json(serde_json::json!({ "engine": "mysql", "compose": COMPOSE }))
        .await
        .assert_ok()
        .json();
    assert_eq!(refused["error"], "The hub no longer adds MySQL.");

    Ok(())
}

#[laravel::test]
async fn an_empty_password_is_filled_in_and_a_set_one_is_not_called_generated(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("registry-1.docker.io/*", serde_json::json!({ "tags": ["8.4.0"] }));
    let session = unlocked(&app).await?;
    let project = create!(Project { name: "Lab" }).await?;
    let service = service(&project, None).await?;
    let draft = async |env: &str| -> serde_json::Value {
        app.post(format!("/services/{}/database-drafts", service.uuid))
            .with_cookies_from(&session)
            .json(serde_json::json!({ "engine": "redis", "compose": COMPOSE, "env": env }))
            .await
            .assert_ok()
            .json()
    };

    let filled = draft("REDIS_PASSWORD=\nTZ=UTC\n").await;
    assert_eq!(filled["generated"], true);
    assert_eq!(filled["note"], serde_json::Value::Null);
    let env = filled["env"].as_str().unwrap();
    assert!(!env.contains("REDIS_PASSWORD=\n"));
    assert_eq!(env.matches("REDIS_PASSWORD=").count(), 1);

    let kept = draft("REDIS_PASSWORD=hunter2\n").await;
    assert_eq!(kept["generated"], false);
    assert_eq!(kept["env"], "REDIS_PASSWORD=hunter2");

    Ok(())
}

#[laravel::test]
async fn pages_get_the_engines_and_their_versions_from_the_hub(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with(
        "registry-1.docker.io/*",
        serde_json::json!({ "tags": ["12.1.2", "11.8.5", "11.8"] }),
    );
    let session = unlocked(&app).await?;
    let project = create!(Project { name: "Lab" }).await?;
    let service = service(&project, None).await?;
    let database = database(&project, None, 0).await?;

    for page in [
        format!("/projects/{}", project.uuid),
        format!("/services/{}", service.uuid),
        format!("/databases/{}", database.uuid),
    ] {
        app.get(&page)
            .with_cookies_from(&session)
            .await
            .assert_ok()
            .assert_inertia()
            .has_count("engines", 6)
            .equals("engines.0.key", "postgres")
            .equals("engines.0.brand", "postgresql")
            .equals("engines.2.key", "mysql")
            .equals("engines.2.offered", false);
    }

    let versions: serde_json::Value = app
        .get("/database-engines/mariadb/versions")
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .json();
    assert_eq!(
        versions,
        serde_json::json!({
            "latest": "12.1.2",
            "choices": [
                { "version": "12.1.2", "long_term": false },
                { "version": "11.8.5", "long_term": true },
            ],
            "from_registry": true,
        })
    );
    app.get("/database-engines/oracle/versions")
        .with_cookies_from(&session)
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn mysql_and_redis_in_a_compose_file_are_still_recognised(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let project = create!(Project { name: "Lab" }).await?;
    let service = service(&project, None).await?;
    let path = format!("/services/{}", service.uuid);
    let save = async |compose: &str| {
        app.put(&path)
            .with_cookies_from(&session)
            .from(&path)
            .form([("compose", compose)])
            .await
            .assert_redirect();
    };

    save("services:\n  db:\n    image: mysql:8.4\n  cache:\n    image: redis:7@sha256:abc\n").await;
    let found = Database::query().order_by(Database::name.asc()).get().await?;
    assert_eq!(found.len(), 2);
    let [cache, db] = [&found[0], &found[1]];
    assert_eq!((db.kind(), db.version.as_deref()), (Some(Engine::MySql), Some("8.4")));
    assert_eq!(db.dump_extension(), Some("sql"));
    assert_eq!(cache.kind(), Some(Engine::Redis));
    assert_eq!(cache.dump_extension(), None);

    // There is no dump to download, and saying so touches no machine.
    app.get(format!("/databases/{}", cache.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("dump_tool", Option::<String>::None);
    update!(Service::query().filter(Service::id.eq(service.id)) { status: "running" }).await?;
    app.get(format!("/databases/{}", cache.uuid))
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals("database.status", "running");
    app.get(format!("/databases/{}/dump", cache.uuid))
        .with_cookies_from(&session)
        .from(&path)
        .await
        .assert_redirect();

    // The page names what the file runs now, not what it ran when it was found.
    save("services:\n  db:\n    image: mysql:9.1.0\n  cache:\n    image: docker.io/valkey/valkey:9.0.1\n").await;
    let db = Database::find_or_fail(db.id).await?;
    assert_eq!(db.version.as_deref(), Some("9.1.0"));
    let cache = Database::find_or_fail(cache.id).await?;
    assert_eq!(
        (cache.engine.as_str(), cache.version.as_deref()),
        ("valkey", Some("9.0.1"))
    );

    Ok(())
}

#[laravel::test]
async fn a_database_of_an_unknown_engine_still_opens(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let project = create!(Project { name: "Lab" }).await?;
    let mut database = database(&project, None, 3306).await?;
    update!(database { engine: "cockroach" }).await?;

    assert_eq!(database.kind(), None);
    app.get(format!("/databases/{}", database.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok();

    Ok(())
}

#[laravel::test]
async fn a_database_in_a_compose_file_shows_its_own_state_name_and_icon(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let project = create!(Project { name: "Lab" }).await?;
    let nas = server("nas", None).await?;
    let mut blog = service(&project, Some(nas.id)).await?;
    let labels = "    labels: {rizzy.name: Wiki database, rizzy.icon: star}\n";
    update!(blog {
        compose: COMPOSE.replace("    volumes: ['pg", &format!("{labels}    volumes: ['pg")),
        status: "running",
    })
    .await?;
    databases::adopt_detected(&blog).await?;
    let database = Database::query().first_or_fail().await?;
    let page = format!("/databases/{}", database.uuid);

    let container = |name: &str, state: &str| ContainerSample {
        name: format!("blog-abc123-{name}"),
        state: state.into(),
        exit_code: i64::from(state != "running"),
        restart_policy: "always".into(),
        stack: Some("blog-abc123".into()),
        ..ContainerSample::default()
    };
    for (web, db, shown) in [
        ("exited", Some("running"), "running"),
        ("running", Some("exited"), "down"),
        ("running", None, "new"),
    ] {
        let mut containers = vec![container("web", web)];
        containers.extend(db.map(|state| container("db", state)));
        // It takes two bad looks to call one down.
        for _ in 0..3 {
            let sample = Sample {
                cpu_percent: None,
                memory: None,
                disk: None,
                containers: Ok(containers.clone()),
            };
            health_watch::record(
                Some(Server::find_or_fail(nas.id).await?),
                &laravel::config().section::<Hub>().containers(),
                Ok(sample),
                laravel::now().timestamp(),
            )
            .await?;
        }

        app.get(&page)
            .with_cookies_from(&session)
            .await
            .assert_ok()
            .assert_inertia()
            .equals("database.status", shown)
            .equals("database.seen.detail", Option::<String>::None)
            .equals("display.name", "Wiki database")
            .equals("display.icon", "star");
    }

    Ok(())
}
