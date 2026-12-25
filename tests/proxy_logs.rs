use app::models::{Server, Service, User};
use app::support::proxy_logs;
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

/// Port 1 on loopback refuses at once, so the install's background deploy fails fast.
async fn install_grafana(app: &Application) -> laravel::Result<Service> {
    let session = unlocked(app).await?;
    let server = create!(Server {
        name: "home",
        host: "127.0.0.1",
        port: 1,
        username: "podman",
        public_key: "",
        wg_address: Some("10.213.7.2"),
    })
    .await?;
    app.post("/apps/grafana/installs")
        .with_cookies_from(&session)
        .form([("server", server.uuid.to_string())])
        .await
        .assert_redirect();

    Ok(Service::query()
        .order_by(Service::id.desc())
        .first()
        .await?
        .expect("installed"))
}

#[laravel::test]
async fn a_grafana_install_takes_the_proxies_access_logs(app: Application) -> laravel::Result<()> {
    assert_eq!(proxy_logs::sink().await?, None);

    let grafana = install_grafana(&app).await?;
    let stack = grafana.stack().unwrap();

    assert_eq!(grafana.variables()["LOKI_PORT"], "3100");
    assert!(
        stack
            .services
            .iter()
            .any(|s| s.image.starts_with("docker.io/grafana/loki:"))
    );
    assert_eq!(
        proxy_logs::sink().await?.map(|sink| sink.endpoint),
        Some("http://10.213.7.2:3100/otlp/v1/logs".to_owned())
    );

    Ok(())
}

#[laravel::test]
async fn an_older_grafana_install_gets_loki_on_its_next_deploy(app: Application) -> laravel::Result<()> {
    let mut grafana = install_grafana(&app).await?;
    let env: String = grafana
        .env
        .as_deref()
        .unwrap()
        .lines()
        .filter(|line| !line.starts_with("LOKI_PORT="))
        .map(|line| format!("{line}\n"))
        .collect();
    update!(grafana {
        compose: include_str!("fixtures/grafana-before-loki.yml"),
        env: Some(env),
    })
    .await?;
    assert_eq!(proxy_logs::sink().await?, None);

    let report = proxy_logs::upgrade(&mut grafana).await?;

    assert!(report.unwrap().contains("port 3100"));
    assert!(grafana.compose.contains("grafana/loki"));
    assert_eq!(grafana.variables()["LOKI_PORT"], "3100");
    assert!(grafana.variables().contains_key("ADMIN_PASSWORD"), "keeps its secrets");
    assert!(proxy_logs::sink().await?.is_some());
    assert_eq!(proxy_logs::upgrade(&mut grafana).await?, None, "only once");

    Ok(())
}

/// Connecting Authentik hands an older Grafana the catalog's Compose file, Loki included, but
/// no port for it.
#[laravel::test]
async fn an_older_grafana_with_lokis_compose_but_no_port_gets_one(app: Application) -> laravel::Result<()> {
    let mut grafana = install_grafana(&app).await?;
    let env: String = grafana
        .env
        .as_deref()
        .unwrap()
        .lines()
        .filter(|line| !line.starts_with("LOKI_PORT="))
        .map(|line| format!("{line}\n"))
        .collect();
    update!(grafana { env: Some(env) }).await?;
    assert_eq!(proxy_logs::sink().await?, None);

    let report = proxy_logs::upgrade(&mut grafana).await?;

    assert!(report.unwrap().contains("port 3100"));
    assert_eq!(grafana.variables()["LOKI_PORT"], "3100");
    assert!(grafana.variables().contains_key("ADMIN_PASSWORD"), "keeps its secrets");
    assert!(proxy_logs::sink().await?.is_some());

    Ok(())
}

#[laravel::test]
async fn a_grafana_somebody_wrote_keeps_its_compose_file(app: Application) -> laravel::Result<()> {
    let mut grafana = install_grafana(&app).await?;
    let mine = "services:\n  grafana:\n    image: docker.io/grafana/grafana:12.0.0\n    ports: ['${BIND_IP}:3000:3000']\n    \
                volumes: ['mydata:/var/lib/grafana']\nvolumes:\n  mydata:\n";
    update!(grafana {
        compose: mine,
        env: Some("BIND_IP=10.213.7.2\n".to_owned()),
    })
    .await?;

    assert_eq!(proxy_logs::upgrade(&mut grafana).await?, None);
    assert_eq!(grafana.compose, mine);
    assert!(!grafana.variables().contains_key("LOKI_PORT"));

    Ok(())
}
