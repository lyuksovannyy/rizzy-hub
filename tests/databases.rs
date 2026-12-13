use app::models::{Database, Project, Server, Service, User};
use app::support::databases::{self, links};
use hub_ops::Engine;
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
async fn a_new_database_gets_generated_credentials_and_starts_deploying(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let project = create!(Project { name: "Lab" }).await?;

    app.post(format!("/projects/{}/databases", project.uuid))
        .with_cookies_from(&session)
        .form([
            ("name", "main"),
            ("engine", "postgres"),
            ("version", ""),
            ("server", "local"),
        ])
        .await
        .assert_redirect();

    let database = Database::query().first().await?.expect("database created");
    assert_eq!(database.kind(), Engine::Postgres);
    assert_eq!(database.version.as_deref(), Some("18"));
    assert_eq!(database.username.as_deref(), Some("main"));
    assert_eq!(database.password.as_deref().map(String::len), Some(48));
    assert_ne!(database.password.as_deref(), database.root_password.as_deref());
    assert!(database.container.starts_with("main-db-"));

    app.get(format!("/databases/{}", database.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok();

    Ok(())
}

#[laravel::test]
async fn bad_names_engines_and_versions_are_refused(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let project = create!(Project { name: "Lab" }).await?;
    let path = format!("/projects/{}", project.uuid);

    for (field, form) in [
        (
            "name",
            [
                ("name", "Main DB"),
                ("engine", "mariadb"),
                ("version", ""),
                ("server", "local"),
            ],
        ),
        (
            "engine",
            [
                ("name", "main"),
                ("engine", "oracle"),
                ("version", ""),
                ("server", "local"),
            ],
        ),
        (
            "version",
            [
                ("name", "main"),
                ("engine", "mariadb"),
                ("version", "11 --privileged"),
                ("server", "local"),
            ],
        ),
    ] {
        app.post(format!("{path}/databases"))
            .with_cookies_from(&session)
            .from(&path)
            .form(form)
            .await
            .assert_redirect_back_with_errors(&[field]);
    }

    assert!(Database::query().first().await?.is_none());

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

    app.get(&path).with_cookies_from(&session).await.assert_ok();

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
    assert_eq!(adopted.kind(), Engine::Postgres);
    assert_eq!(adopted.version.as_deref(), Some("16"));
    assert!(!adopted.is_managed());
    assert_eq!(Service::find_or_fail(service.id).await?.compose, COMPOSE);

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
        runner: Some("an-earlier-hub".to_owned())
    })
    .await?;

    app.get(format!("/databases/{}", database.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok();

    assert_eq!(Database::find_or_fail(database.id).await?.status, "failed");

    Ok(())
}
