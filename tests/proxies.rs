use app::models::{DnsProvider, ManagedDnsRecord, Project, Proxy, Server, Service, ServiceDomain, User};
use app::support::proxies;
use laravel::http::Method;
use laravel::http::client::{self, Request};
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

const ZONE: &str = "023e105f4ecef8ad9ca31a8372d0c353";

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

/// Port 1 on loopback refuses at once, so every SSH call fails fast instead of hanging.
async fn server(name: &str, wg_address: &str, wg_endpoint: Option<&str>) -> laravel::Result<Server> {
    create!(Server {
        name,
        host: "127.0.0.1",
        port: 1,
        username: "podman",
        public_key: "",
        wg_address: Some(wg_address),
        wg_endpoint: wg_endpoint,
    })
    .await
}

struct Setup {
    proxy: Proxy,
    service: Service,
}

/// A VPS with a proxy and a home server running the service, as in the gateway setup.
async fn setup(service_server: Option<&Server>) -> laravel::Result<Setup> {
    let vps = server("vps", "10.213.7.1", Some("203.0.113.10")).await?;
    let proxy = create!(Proxy { server: &vps }).await?;
    let project = create!(Project { name: "Home lab" }).await?;
    let service = create!(Service {
        project: &project,
        server_id: service_server.map(|s| s.id),
        name: "Blog",
        app_name: "blog-abc123",
        compose: "services:\n  web:\n    image: docker.io/library/nginx:1.27\n    ports: ['8080:80']\n",
    })
    .await?;

    Ok(Setup { proxy, service })
}

fn ok(result: serde_json::Value) -> serde_json::Value {
    json!({ "success": true, "errors": [], "messages": [], "result": result })
}

fn fake_cloudflare() -> client::HttpFake {
    client::fake()
        .prevent_stray_requests()
        .with("api.cloudflare.com/*", |request: &Request| match *request.method() {
            Method::GET => json!({
                "success": true, "errors": [],
                "result": [{ "id": ZONE, "name": "example.com", "status": "active" }],
                "result_info": { "page": 1, "total_pages": 1 },
            }),
            Method::DELETE => ok(json!({ "id": "x" })),
            _ => {
                let body: serde_json::Value = request.json().unwrap();
                ok(json!({
                    "id": format!("rec-{}", body["name"].as_str().unwrap()),
                    "name": body["name"], "type": body["type"], "content": "x", "ttl": 1,
                }))
            }
        })
}

async fn cloudflare() -> laravel::Result<DnsProvider> {
    create!(DnsProvider {
        name: "Main",
        kind: "cloudflare",
        token: "cf-token"
    })
    .await
}

#[laravel::test]
async fn a_domain_needs_the_service_on_a_wireguard_server(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let Setup { proxy, service } = setup(None).await?;

    app.post(format!("/services/{}/domains", service.id))
        .with_cookies_from(&session)
        .from(&format!("/services/{}", service.id))
        .form([
            ("hostname", "web.example.com".to_owned()),
            ("protocol", "http".to_owned()),
            ("port", "8080".to_owned()),
            ("proxy", proxy.id.to_string()),
        ])
        .await
        .assert_redirect_back_with_errors(&["hostname"]);
    app.assert_database_count("service_domains", 0).await;

    Ok(())
}

#[laravel::test]
async fn an_http_domain_points_dns_at_the_proxy(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home", "10.213.7.2", None).await?;
    let Setup { proxy, service } = setup(Some(&home)).await?;
    cloudflare().await?;
    let http = fake_cloudflare();

    app.post(format!("/services/{}/domains", service.id))
        .with_cookies_from(&session)
        .form([
            ("hostname", "Web.Example.com".to_owned()),
            ("protocol", "http".to_owned()),
            ("port", "8080".to_owned()),
            ("proxy", proxy.id.to_string()),
        ])
        .await
        .assert_redirect();

    let domain = ServiceDomain::query().first().await?.expect("domain saved");
    assert_eq!(domain.hostname, "web.example.com");
    assert_eq!(domain.public_port, 443);
    http.assert_sent(|request| {
        let body = request.data();
        *request.method() == Method::POST
            && body["type"] == "A"
            && body["name"] == "web.example.com"
            && body["content"] == "203.0.113.10"
    });
    app.assert_database_has(
        "managed_dns_records",
        json!({ "name": "web.example.com", "owner": format!("domain:{}", domain.id) }),
    )
    .await;
    // The test server can't be reached, so the push is recorded as failed, not skipped.
    assert_eq!(Proxy::find_or_fail(proxy.id).await?.status, "failed");

    Ok(())
}

#[laravel::test]
async fn a_raw_port_gets_an_srv_record_and_must_be_free(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home", "10.213.7.2", None).await?;
    let Setup { proxy, service } = setup(Some(&home)).await?;
    cloudflare().await?;
    let _http = fake_cloudflare();
    let minecraft = |public_port: &str| {
        vec![
            ("hostname", "play.example.com".to_owned()),
            ("protocol", "tcp".to_owned()),
            ("port", "25565".to_owned()),
            ("public_port", public_port.to_owned()),
            ("srv_service", "minecraft".to_owned()),
            ("proxy", proxy.id.to_string()),
        ]
    };

    app.post(format!("/services/{}/domains", service.id))
        .with_cookies_from(&session)
        .form(minecraft("25565"))
        .await
        .assert_redirect();
    app.assert_database_has(
        "managed_dns_records",
        json!({ "name": "_minecraft._tcp.play.example.com", "record_type": "SRV" }),
    )
    .await;

    for taken in ["25565", "443", "51820"] {
        app.post(format!("/services/{}/domains", service.id))
            .with_cookies_from(&session)
            .from(&format!("/services/{}", service.id))
            .form(minecraft(taken))
            .await
            .assert_redirect_back_with_errors(&["public_port"]);
    }
    app.assert_database_count("service_domains", 1).await;

    Ok(())
}

#[laravel::test]
async fn removing_a_domain_releases_its_records(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home", "10.213.7.2", None).await?;
    let Setup { proxy, service } = setup(Some(&home)).await?;
    cloudflare().await?;
    let http = fake_cloudflare();

    app.post(format!("/services/{}/domains", service.id))
        .with_cookies_from(&session)
        .form([
            ("hostname", "web.example.com".to_owned()),
            ("protocol", "http".to_owned()),
            ("port", "8080".to_owned()),
            ("proxy", proxy.id.to_string()),
        ])
        .await
        .assert_redirect();
    let domain = ServiceDomain::query().first().await?.expect("domain saved");

    app.delete(format!("/service-domains/{}", domain.id))
        .with_cookies_from(&session)
        .await
        .assert_redirect();

    http.assert_sent(|request| *request.method() == Method::DELETE);
    assert_eq!(ManagedDnsRecord::query().count().await?, 0);
    app.assert_database_count("service_domains", 0).await;

    Ok(())
}

#[laravel::test]
async fn a_server_running_a_proxy_stays(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let Setup { proxy, .. } = setup(None).await?;

    app.delete(format!("/servers/{}", proxy.server_id))
        .with_cookies_from(&session)
        .await
        .assert_redirect();

    app.assert_database_count("servers", 1).await;

    Ok(())
}

#[laravel::test]
async fn an_unreachable_server_gets_no_proxy(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let vps = server("vps", "10.213.7.1", None).await?;

    app.post(format!("/servers/{}/proxy", vps.id))
        .with_cookies_from(&session)
        .form([("acme_email", "me@example.com")])
        .await
        .assert_redirect();

    app.assert_database_count("proxies", 0).await;

    Ok(())
}

#[laravel::test]
async fn services_on_the_hub_machine_route_to_its_wireguard_address(_app: Application) -> laravel::Result<()> {
    let Setup { service, .. } = setup(None).await?;
    assert_eq!(proxies::upstream(&service).await?, None);

    let mut hub = server("hub", "10.213.7.4", None).await?;
    update!(hub { local: true }).await?;

    assert_eq!(proxies::upstream(&service).await?, Some("10.213.7.4".parse().unwrap()));
    assert_eq!(proxies::public_address(&hub), None);

    Ok(())
}
