use app::models::{Certificate, DnsProvider, ManagedDnsRecord, Project, Proxy, Server, Service, ServiceDomain, User};
use app::support::certificates;
use app::support::proxies;
use laravel::http::Method;
use laravel::http::client::{self, Request};
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};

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
    let Setup { service, .. } = setup(None).await?;

    app.post(format!("/services/{}/domains", service.uuid))
        .with_cookies_from(&session)
        .from(&format!("/services/{}", service.uuid))
        .form([
            ("hostname", "web.example.com".to_owned()),
            ("protocol", "http".to_owned()),
            ("port", "8080".to_owned()),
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

    app.post(format!("/services/{}/domains", service.uuid))
        .with_cookies_from(&session)
        .form([
            ("hostname", "Web.Example.com".to_owned()),
            ("protocol", "http".to_owned()),
            ("port", "8080".to_owned()),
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
    let Setup { service, .. } = setup(Some(&home)).await?;
    cloudflare().await?;
    let _http = fake_cloudflare();
    let minecraft = |public_port: &str| {
        vec![
            ("hostname", "play.example.com".to_owned()),
            ("protocol", "tcp".to_owned()),
            ("port", "25565".to_owned()),
            ("public_port", public_port.to_owned()),
            ("srv_service", "minecraft".to_owned()),
        ]
    };

    app.post(format!("/services/{}/domains", service.uuid))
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
        app.post(format!("/services/{}/domains", service.uuid))
            .with_cookies_from(&session)
            .from(&format!("/services/{}", service.uuid))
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
    let Setup { service, .. } = setup(Some(&home)).await?;
    cloudflare().await?;
    let http = fake_cloudflare();

    app.post(format!("/services/{}/domains", service.uuid))
        .with_cookies_from(&session)
        .form([
            ("hostname", "web.example.com".to_owned()),
            ("protocol", "http".to_owned()),
            ("port", "8080".to_owned()),
        ])
        .await
        .assert_redirect();
    let domain = ServiceDomain::query().first().await?.expect("domain saved");

    app.delete(format!("/service-domains/{}", domain.uuid))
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

    let server = Server::find_or_fail(proxy.server_id).await?;

    app.delete(format!("/servers/{}", server.uuid))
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

    app.post("/proxies")
        .with_cookies_from(&session)
        .form([
            ("server", vps.uuid.to_string()),
            ("acme_email", "me@example.com".to_owned()),
        ])
        .await
        .assert_invalid(&["install"]);

    app.assert_database_count("proxies", 0).await;

    Ok(())
}

#[laravel::test]
async fn a_docker_server_gets_no_proxy_yet(app: Application) -> laravel::Result<()> {
    let hub = app.config().section::<app::config::hub::Hub>().clone();
    let mut ct = server("ct", "10.213.7.4", None).await?;
    update!(ct { runtime: "docker" }).await?;

    let refusal = proxies::install(&hub, &ct, None).await?.unwrap_err();

    assert_eq!(
        refusal,
        "The proxy runs on Podman only, and ct runs Docker. Pick a server that runs Podman."
    );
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

fn domain_form(hostname: &str) -> [(&'static str, String); 3] {
    [
        ("hostname", hostname.to_owned()),
        ("protocol", "http".to_owned()),
        ("port", "8080".to_owned()),
    ]
}

#[laravel::test]
async fn a_lan_name_needs_somebody_to_answer_it_and_makes_no_dns_records(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home", "10.213.7.2", None).await?;
    let Setup { mut proxy, service } = setup(Some(&home)).await?;
    cloudflare().await?;
    let http = fake_cloudflare();
    let back = format!("/services/{}", service.uuid);

    app.post(format!("/services/{}/domains", service.uuid))
        .with_cookies_from(&session)
        .from(&back)
        .form(domain_form("mail.lan"))
        .await
        .assert_redirect_back_with_errors(&["hostname"]);

    update!(proxy {
        lan_address: Some("192.168.1.5")
    })
    .await?;
    for hostname in ["nas.home.arpa", ""] {
        app.post(format!("/services/{}/domains", service.uuid))
            .with_cookies_from(&session)
            .from(&back)
            .form(domain_form(hostname))
            .await
            .assert_redirect_back_with_errors(&["hostname"]);
    }

    app.post(format!("/services/{}/domains", service.uuid))
        .with_cookies_from(&session)
        .form(domain_form("Mail.lan"))
        .await
        .assert_redirect();

    app.assert_database_has("service_domains", json!({ "hostname": "mail.lan", "scope": "lan" }))
        .await;
    http.assert_not_sent(|request| *request.method() == Method::POST);
    assert_eq!(
        proxies::answers_for(&proxy).await?.lan,
        vec![("192.168.1.5".parse().unwrap(), "mail.lan".to_owned())]
    );
    let local = Certificate::named(&format!("local:{}", proxy.id))
        .await?
        .expect("signed");
    assert_eq!(local.domains, "mail.lan");

    Ok(())
}

#[laravel::test]
async fn the_wireguard_name_is_chosen_once_and_survives_a_rename(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home", "10.213.7.2", None).await?;
    let Setup { proxy, mut service } = setup(Some(&home)).await?;

    let host = proxies::internal_host(&service).await?;
    app.post(format!("/services/{}/domains", service.uuid))
        .with_cookies_from(&session)
        .form(domain_form(&host))
        .await
        .assert_redirect();

    assert!(
        host.starts_with("home-lab-blog-") && host.ends_with(".internal"),
        "{host}"
    );
    assert_eq!(host.len(), "home-lab-blog-".len() + 6 + ".internal".len());
    app.assert_database_has("service_domains", json!({ "hostname": host, "scope": "internal" }))
        .await;
    assert_eq!(
        proxies::answers_for(&proxy).await?.wireguard,
        vec![("10.213.7.1".parse().unwrap(), host.clone())]
    );

    update!(service { name: "Journal" }).await?;
    assert_eq!(proxies::internal_host(&service).await?, host);

    Ok(())
}

#[laravel::test]
async fn a_deploy_gives_the_service_its_wireguard_name(app: Application) -> laravel::Result<()> {
    let home = server("home", "10.213.7.2", None).await?;
    let Setup { service, .. } = setup(Some(&home)).await?;
    let hub = app.config().section::<app::config::hub::Hub>().clone();

    assert!(proxies::ensure_internal(&hub, &service).await?.is_some());
    assert!(proxies::ensure_internal(&hub, &service).await?.is_none());

    let domain = ServiceDomain::query().first().await?.expect("created");
    assert_eq!(domain.scope, "internal");
    assert_eq!(domain.port, 8080);

    Ok(())
}

#[laravel::test]
async fn a_proxy_lan_address_must_be_private(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let Setup { proxy, .. } = setup(None).await?;

    app.put(format!("/proxies/{}", proxy.uuid))
        .with_cookies_from(&session)
        .from("/servers")
        .form([("lan_address", "203.0.113.5")])
        .await
        .assert_redirect_back_with_errors(&["lan_address"]);
    app.put(format!("/local-dns/{}", proxy.uuid))
        .with_cookies_from(&session)
        .from("/local-dns")
        .form([("dns_upstream", "1.1.1.1; rm")])
        .await
        .assert_redirect_back_with_errors(&["dns_upstream"]);

    app.put(format!("/proxies/{}", proxy.uuid))
        .with_cookies_from(&session)
        .form([("lan_address", "192.168.1.5")])
        .await
        .assert_redirect();
    app.put(format!("/local-dns/{}", proxy.uuid))
        .with_cookies_from(&session)
        .form([("dns_upstream", "9.9.9.9")])
        .await
        .assert_redirect();
    // Its server doesn't answer, so the DNS server can't be prepared there.
    app.put(format!("/local-dns/{}", proxy.uuid))
        .with_cookies_from(&session)
        .form([("dns", "1"), ("dns_upstream", "8.8.8.8")])
        .await
        .assert_invalid(&["dns"]);
    let saved = Proxy::find_or_fail(proxy.id).await?;
    assert!(!saved.dns);
    assert_eq!(saved.lan_address.as_deref(), Some("192.168.1.5"));
    assert_eq!(saved.dns_upstream, "9.9.9.9");

    Ok(())
}

#[laravel::test]
async fn the_authority_signs_only_local_names_and_downloads(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let authority = certificates::authority().await?;
    assert_eq!(certificates::authority().await?.id, authority.id);

    let (cert_pem, _, _) = certificates::sign_local(&authority, &["mail.lan".to_owned()]).unwrap();
    let (_, pem) = x509_parser::pem::parse_x509_pem(cert_pem.as_bytes()).unwrap();
    let cert = pem.parse_x509().unwrap();
    assert_eq!(cert.issuer().to_string(), "CN=Rizzy Hub local authority, O=Rizzy Hub");

    let (_, ca_pem) = x509_parser::pem::parse_x509_pem(authority.cert_pem.as_bytes()).unwrap();
    let ca = ca_pem.parse_x509().unwrap();
    let constraints = ca.name_constraints().unwrap().expect("constrained");
    assert_eq!(constraints.value.permitted_subtrees.as_ref().map(Vec::len), Some(4));
    assert!(cert.verify_signature(Some(ca.public_key())).is_ok());

    app.get("/certificate-authority")
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_see("BEGIN CERTIFICATE");

    Ok(())
}

#[laravel::test]
async fn a_domain_can_route_to_something_the_hub_does_not_run(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let Setup { proxy, .. } = setup(None).await?;
    cloudflare().await?;
    let http = fake_cloudflare();
    let mailcow = |target: &str, hostname: &str| {
        vec![
            ("hostname", hostname.to_owned()),
            ("protocol", "http".to_owned()),
            ("target", target.to_owned()),
            ("target_https", "1".to_owned()),
        ]
    };

    for target in ["127.0.0.1", "mail cow:8443", ""] {
        app.post(format!("/proxies/{}/routes", proxy.uuid))
            .with_cookies_from(&session)
            .from("/proxies")
            .form(mailcow(target, "mail.example.com"))
            .await
            .assert_redirect_back_with_errors(&["target"]);
    }

    app.post(format!("/proxies/{}/routes", proxy.uuid))
        .with_cookies_from(&session)
        .form(mailcow("127.0.0.1:8443", "mail.example.com"))
        .await
        .assert_redirect();

    let route = ServiceDomain::query().first().await?.expect("route saved");
    assert_eq!(route.scope, "public");
    assert_eq!(route.service_id, None);
    assert_eq!(route.target_host.as_deref(), Some("127.0.0.1"));
    assert!(route.target_https);
    assert_eq!(route.public_port, 443);
    http.assert_sent(|request| {
        request
            .json::<serde_json::Value>()
            .is_ok_and(|b| b["content"] == "203.0.113.10")
    });

    app.delete(format!("/service-domains/{}", route.uuid))
        .with_cookies_from(&session)
        .await
        .assert_redirect();
    app.assert_database_count("service_domains", 0).await;

    Ok(())
}

#[laravel::test]
async fn the_hostname_decides_the_reach(_app: Application) -> laravel::Result<()> {
    use hub_ops::proxy::Scope;

    for (hostname, scope) in [
        ("nas.lan", Scope::Lan),
        ("Grafana.HOME.", Scope::Lan),
        ("nas.example.com", Scope::Public),
        ("nas.home.arpa", Scope::Public),
        ("homelab.com", Scope::Public),
        ("nas.internal", Scope::Internal),
    ] {
        assert_eq!(proxies::scope_for(hostname), scope, "{hostname}");
    }

    Ok(())
}

#[laravel::test]
async fn the_proxy_and_local_dns_tabs_list_every_proxy(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let Setup { proxy, mut service } = setup(None).await?;
    update!(service {
        icon: Some("note".to_owned()),
        color: Some("pink".to_owned())
    })
    .await?;
    let spare = server("spare", "10.213.7.3", None).await?;
    for (hostname, managed) in [("blog.internal", true), ("mail.example.com", false)] {
        create!(ServiceDomain {
            service_id: Some(service.id),
            proxy: &proxy,
            hostname: hostname,
            protocol: "http",
            scope: if managed { "internal" } else { "public" },
            port: 8080,
            public_port: 443,
            managed: managed,
        })
        .await?;
    }

    app.get("/proxies")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .component("Proxies/Index")
        .has_count("proxies", 1)
        .equals("proxies.0.uuid", proxy.uuid.to_string())
        .equals("proxies.0.server.name", "vps")
        .equals("proxies.0.public_address", "203.0.113.10")
        .equals("proxies.0.hosts", 2)
        .equals("proxies.0.on_lan", false)
        .has_count("proxies.0.moves", 0)
        .equals(
            "proxies.0.kept_by",
            "No other proxy can serve mail.example.com. Remove it there first, or install another proxy.",
        )
        .equals("machines.0.uuid", spare.uuid.to_string());
    app.get("/local-dns")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .component("LocalDns/Index")
        .equals("servers.0.uuid", proxy.uuid.to_string())
        .has_count("names", 1)
        .equals("names.0.hostname", "blog.internal")
        .equals("names.0.address", "10.213.7.1")
        .equals("names.0.server.name", "vps")
        .equals("names.0.service.name", "Blog")
        .equals("names.0.service.icon", "note")
        .equals("names.0.service.color", "pink");

    Ok(())
}

#[laravel::test]
async fn the_hosts_tab_lists_every_route_with_its_guard_and_certificate(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let Setup { proxy, service } = setup(None).await?;
    let home = server("home", "10.213.7.2", None).await?;
    let second = create!(Proxy {
        server: &home,
        lan_address: Some("192.168.1.5"),
        dns: true,
    })
    .await?;
    create!(Certificate {
        name: "*.example.com",
        kind: "wildcard",
        domains: "*.example.com,example.com",
        cert_pem: "BEGIN SECRET",
        key_pem: "k",
        expires_at: Some(Timestamp::now() + (5 * 24).hours()),
    })
    .await?;
    // In the order the page lists them.
    let closed = create!(ServiceDomain {
        service_id: Some(service.id),
        proxy: &proxy,
        hostname: "a.example.com",
        protocol: "http",
        scope: "public",
        port: 8080,
        public_port: 443,
        guarded: true,
    })
    .await?;
    create!(ServiceDomain {
        proxy: &second,
        hostname: "b.lan",
        protocol: "tcp",
        scope: "lan",
        port: 22,
        public_port: 2222,
        target_host: Some("192.168.1.1"),
    })
    .await?;
    create!(ServiceDomain {
        service_id: Some(service.id),
        proxy: &proxy,
        hostname: "c.example.org",
        protocol: "http",
        scope: "public",
        port: 8080,
        public_port: 443,
    })
    .await?;
    let provider = cloudflare().await?;
    create!(ManagedDnsRecord {
        dns_provider: &provider,
        zone_id: ZONE,
        record_id: "rec",
        name: "a.example.com",
        record_type: "A",
        owner: closed.dns_owner(),
    })
    .await?;
    let _http = fake_cloudflare();

    let page = app.get("/hosts").with_cookies_from(&session).await.assert_inertia();
    page.component("Hosts/Index")
        .has_count("hosts", 3)
        .has_count("proxies", 2)
        .equals("hosts.0.uuid", closed.uuid.to_string())
        .equals("hosts.0.service.name", "Blog")
        .equals("hosts.0.project.name", "Home lab")
        .equals("hosts.0.server.name", "vps")
        .equals("hosts.0.guard", "closed")
        .equals("hosts.0.certificate.state", "expiring")
        .equals("hosts.0.records.0", "A a.example.com")
        .equals("hosts.0.on_lan", json!(null))
        .equals("hosts.1.on_lan", true)
        .equals("proxies.1.on_lan", true)
        .equals("hosts.1.server.name", "home")
        .equals("hosts.1.service", json!(null))
        .equals("hosts.1.target_host", "192.168.1.1")
        .equals("hosts.1.certificate", json!(null))
        .equals("hosts.2.guard", "open")
        .equals("hosts.2.certificate.state", "proxy")
        .deferred("default", &["zones"]);
    page.load_deferred_props()
        .await
        .equals("zones.names.0", "example.com")
        .has_count("zones.unread", 0);
    app.get("/proxies")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        // The one at home passes on what the other serves.
        .equals("proxies.0.on_lan", true)
        .equals("proxies.1.on_lan", true);

    Ok(())
}

#[laravel::test]
async fn an_account_that_does_not_answer_is_named_on_the_hosts_tab(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    cloudflare().await?;
    let _http = client::fake().with(
        "api.cloudflare.com/*",
        client::response().status(403).json(json!({
            "success": false, "errors": [{ "code": 9109, "message": "Invalid access token" }], "result": null,
        })),
    );

    app.get("/hosts")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .load_deferred_props()
        .await
        .has_count("zones.names", 0)
        .equals("zones.unread.0", "Main");

    Ok(())
}

#[laravel::test]
async fn each_wireguard_name_gets_a_certificate_of_its_own(_app: Application) -> laravel::Result<()> {
    let Setup { proxy, .. } = setup(None).await?;
    let names = ["a.lan", "b-x1.internal", "c-y2.internal", "d.home"].map(str::to_owned);

    let signed = certificates::local(proxy.id, &names).await?;
    let mut domains: Vec<&str> = signed.iter().map(|c| c.domains.as_str()).collect();
    domains.sort_unstable();
    assert_eq!(domains, ["a.lan,d.home", "b-x1.internal", "c-y2.internal"]);

    certificates::local(proxy.id, &names[..1]).await?;
    let left: Vec<String> = Certificate::query()
        .filter(Certificate::kind.eq("local"))
        .get()
        .await?
        .into_iter()
        .map(|c| c.domains)
        .collect();
    assert_eq!(left, ["a.lan"]);

    certificates::local(proxy.id, &[]).await?;
    assert!(
        !Certificate::query()
            .filter(Certificate::kind.eq("local"))
            .exists()
            .await?
    );

    Ok(())
}

#[laravel::test]
async fn renewing_forgets_the_certificates_of_proxies_that_are_gone(app: Application) -> laravel::Result<()> {
    let Setup { proxy, .. } = setup(None).await?;
    let hub = app.config().section::<app::config::hub::Hub>().clone();
    let gone = proxy.id + 1;
    certificates::local(gone, &["nas.lan".to_owned(), "nas.internal".to_owned()]).await?;
    let kept = certificates::local(proxy.id, &["blog.lan".to_owned()]).await?;

    proxies::renew_certificates(&hub).await?;

    let left = Certificate::query().filter(Certificate::kind.eq("local")).get().await?;
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].id, kept[0].id);

    Ok(())
}

#[laravel::test]
async fn a_service_says_its_guard_is_closed_like_the_hosts_tab(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let Setup { proxy, service } = setup(None).await?;
    let project = Project::find_or_fail(service.project_id).await?;
    // There, but its web server was never seen.
    let authentik = create!(Service {
        project: &project,
        name: "Authentik",
        app_name: "authentik-abc123",
        compose: "services: {}",
    })
    .await?;
    create!(ServiceDomain {
        service_id: Some(service.id),
        proxy: &proxy,
        hostname: "mail.example.com",
        protocol: "http",
        scope: "public",
        port: 8080,
        public_port: 443,
        guarded: true,
        authentik_id: Some(authentik.id),
    })
    .await?;

    for (page, guard) in [
        ("/hosts".to_owned(), "hosts.0.guard"),
        (format!("/services/{}?tab=domains", service.uuid), "domains.0.guard"),
    ] {
        app.get(&page)
            .with_cookies_from(&session)
            .await
            .assert_inertia()
            .equals(guard, "closed");
    }

    Ok(())
}

#[laravel::test]
async fn an_internal_name_refuses_udp(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home", "10.213.7.2", None).await?;
    let Setup { service, .. } = setup(Some(&home)).await?;
    let mut form = domain_form("blog.internal");
    for (key, value) in &mut form {
        if *key == "protocol" {
            *value = "udp".to_owned();
        }
    }

    app.post(format!("/services/{}/domains", service.uuid))
        .with_cookies_from(&session)
        .from(&format!("/services/{}", service.uuid))
        .form(form)
        .await
        .assert_redirect_back_with_errors(&["protocol"]);
    assert!(!ServiceDomain::query().exists().await?);

    Ok(())
}

#[laravel::test]
async fn an_outside_route_takes_a_name_or_an_address_with_its_port(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let Setup { proxy, .. } = setup(None).await?;
    cloudflare().await?;
    let _http = fake_cloudflare();
    let route = |hostname: &str, protocol: &str, target: &str, https: bool| {
        let mut form = vec![
            ("hostname", hostname.to_owned()),
            ("protocol", protocol.to_owned()),
            ("target", target.to_owned()),
        ];
        if https {
            form.push(("target_https", "1".to_owned()));
        }
        form
    };

    for (hostname, protocol, target, https) in [
        ("nas.example.com", "http", "nas.lan", false),
        ("vault.example.com", "http", "vault.lan", true),
        ("printer.example.com", "http", "[fd00::5]:631", false),
    ] {
        app.post(format!("/proxies/{}/routes", proxy.uuid))
            .with_cookies_from(&session)
            .form(route(hostname, protocol, target, https))
            .await
            .assert_redirect();
    }
    app.post(format!("/proxies/{}/routes", proxy.uuid))
        .with_cookies_from(&session)
        .from("/proxies")
        .form(route("mc.example.com", "tcp", "minecraft.lan", false))
        .await
        .assert_redirect_back_with_errors(&["target"]);

    for (hostname, target, port) in [
        ("nas.example.com", "nas.lan", 80),
        ("vault.example.com", "vault.lan", 443),
        ("printer.example.com", "fd00::5", 631),
    ] {
        app.assert_database_has(
            "service_domains",
            json!({ "hostname": hostname, "target_host": target, "port": port }),
        )
        .await;
    }

    Ok(())
}

#[laravel::test]
async fn a_wireguard_only_name_can_route_outside_the_hub(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home", "10.213.7.2", None).await?;
    let Setup { proxy, service } = setup(Some(&home)).await?;
    let hub = app.config().section::<app::config::hub::Hub>().clone();
    proxies::ensure_internal(&hub, &service).await?;
    let taken = Service::find_or_fail(service.id)
        .await?
        .internal_host
        .expect("assigned");
    let route = |hostname: &str, protocol: &str| {
        vec![
            ("hostname", hostname.to_owned()),
            ("protocol", protocol.to_owned()),
            ("target", "127.0.0.1:9000".to_owned()),
        ]
    };

    for (hostname, protocol, field) in [
        (taken.as_str(), "http", "hostname"),
        ("nas.internal", "udp", "protocol"),
    ] {
        app.post(format!("/proxies/{}/routes", proxy.uuid))
            .with_cookies_from(&session)
            .from("/proxies")
            .form(route(hostname, protocol))
            .await
            .assert_redirect_back_with_errors(&[field]);
    }
    app.post(format!("/proxies/{}/routes", proxy.uuid))
        .with_cookies_from(&session)
        .form(route("NAS.internal", "http"))
        .await
        .assert_redirect();

    let nas = ServiceDomain::query()
        .filter(ServiceDomain::hostname.eq("nas.internal"))
        .first()
        .await?
        .expect("route saved");
    assert_eq!(nas.scope, "internal");
    assert!(!nas.managed);
    assert!(
        proxies::internal_hosts()
            .await?
            .contains(&("10.213.7.1".parse().unwrap(), "nas.internal".to_owned()))
    );
    assert!(
        Certificate::named(&format!("local:{}:nas.internal", proxy.id))
            .await?
            .is_some()
    );

    app.delete(format!("/service-domains/{}", nas.uuid))
        .with_cookies_from(&session)
        .await
        .assert_redirect();
    assert!(ServiceDomain::find(nas.id).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn the_name_the_hub_gave_a_service_cannot_be_removed(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let home = server("home", "10.213.7.2", None).await?;
    let Setup { service, .. } = setup(Some(&home)).await?;
    let hub = app.config().section::<app::config::hub::Hub>().clone();
    proxies::ensure_internal(&hub, &service).await?;
    let domain = ServiceDomain::query().first().await?.expect("created");
    assert!(domain.managed);

    app.delete(format!("/service-domains/{}", domain.uuid))
        .with_cookies_from(&session)
        .await
        .assert_redirect();
    assert!(ServiceDomain::find(domain.id).await?.is_some());

    proxies::detach(&hub, &service).await?;
    assert!(ServiceDomain::find(domain.id).await?.is_none());

    Ok(())
}
