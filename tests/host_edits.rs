//! Changing a host while it goes on answering, against a stand-in for `ssh`.

use app::models::{DnsProvider, ManagedDnsRecord, Project, Proxy, Server, Service, ServiceDomain, User};
use laravel::http::Method;
use laravel::http::client::{self, Request};
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

mod fake_ssh;

use fake_ssh::FakeServer;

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

async fn proxy_on(name: &str, host: &str, public: &str) -> laravel::Result<(Proxy, FakeServer)> {
    let server = create!(Server {
        name,
        host,
        port: 22,
        username: "podman",
        public_key: "",
        wg_address: Some(format!("10.213.7.{}", public.rsplit('.').next().unwrap_or("9"))),
        wg_endpoint: Some(public),
    })
    .await?;

    Ok((create!(Proxy { server: &server }).await?, FakeServer::new(host)))
}

async fn host(proxy: &Proxy, hostname: &str, protocol: &str) -> laravel::Result<ServiceDomain> {
    create!(ServiceDomain {
        proxy: proxy,
        hostname,
        protocol,
        scope: proxies_scope(hostname),
        port: 8080,
        public_port: if protocol == "http" { 443 } else { 8080 },
        target_host: Some("127.0.0.1"),
    })
    .await
}

fn proxies_scope(hostname: &str) -> &'static str {
    app::support::proxies::scope_for(hostname).slug()
}

/// The hub keeps one address record for `domain`.
async fn kept_record(domain: &ServiceDomain) -> laravel::Result<()> {
    create!(DnsProvider {
        name: "Main",
        kind: "cloudflare",
        token: "cf-token"
    })
    .await?;

    kept_record_of(domain).await
}

/// The same for another name in the same account.
async fn kept_record_of(domain: &ServiceDomain) -> laravel::Result<()> {
    let provider = DnsProvider::query().first_or_fail().await?;
    create!(ManagedDnsRecord {
        dns_provider: &provider,
        zone_id: ZONE,
        record_id: domain.uuid.to_string(),
        name: &domain.hostname,
        record_type: "A",
        owner: domain.dns_owner(),
    })
    .await
    .map(drop)
}

fn fake_cloudflare(takes_changes: bool) -> client::HttpFake {
    client::fake()
        .prevent_stray_requests()
        .with("api.cloudflare.com/*", move |request: &Request| {
            let url = request.url().to_string();
            let id = url.rsplit('/').next().unwrap_or_default();
            let result = match *request.method() {
                Method::GET if url.contains("dns_records") => {
                    json!({ "id": id, "name": "x", "type": "A", "ttl": 1 })
                }
                Method::GET => json!({ "id": ZONE, "name": "example.com", "status": "active" }),
                _ if !takes_changes => {
                    return json!({ "success": false, "errors": [{ "code": 9109, "message": "No edit permission" }] });
                }
                _ => {
                    let body: serde_json::Value = request.json().unwrap();
                    let id = match id {
                        "dns_records" => format!("{} {}", body["type"], body["name"]),
                        id => id.to_owned(),
                    };
                    json!({ "id": id, "name": body["name"], "type": body["type"], "ttl": 1 })
                }
            };
            json!({ "success": true, "errors": [], "result": result })
        })
}

async fn edit(
    app: &Application,
    session: &TestResponse,
    domain: &ServiceDomain,
    proxy: &Proxy,
    form: &[(&str, &str)],
) -> TestResponse {
    let mut fields: Vec<(&str, String)> = form.iter().map(|(name, value)| (*name, (*value).to_owned())).collect();
    fields.push(("proxy", proxy.uuid.to_string()));

    app.put(format!("/service-domains/{}", domain.uuid))
        .with_cookies_from(session)
        .from("/hosts")
        .form(fields)
        .await
}

#[laravel::test]
async fn a_target_changes_in_place(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let (proxy, server) = proxy_on("one", "target.test", "203.0.113.11").await?;
    let nas = host(&proxy, "nas.internal", "http").await?;

    edit(&app, &session, &nas, &proxy, &[("target", "127.0.0.1")])
        .await
        .assert_redirect_back_with_errors(&["target"]);
    edit(
        &app,
        &session,
        &nas,
        &proxy,
        &[("target", "192.168.1.20:5001"), ("target_https", "1")],
    )
    .await
    .assert_redirect();

    let now = ServiceDomain::find_or_fail(nas.id).await?;
    assert_eq!((now.uuid, now.port, now.target_https), (nas.uuid, 5001, true));
    let routes = server.routes();
    assert!(routes.contains("https://192.168.1.20:5001"), "{routes}");
    assert!(!routes.contains("127.0.0.1:8080"), "{routes}");

    Ok(())
}

#[laravel::test]
async fn a_service_keeps_its_name_when_its_port_changes(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let (proxy, _) = proxy_on("one", "port.test", "203.0.113.12").await?;
    let project = create!(Project { name: "Home lab" }).await?;
    let service = create!(Service {
        project: &project,
        server_id: Some(proxy.server_id),
        name: "Blog",
        app_name: "blog-abc123",
        compose: "services: {}\n",
    })
    .await?;
    let blog = create!(ServiceDomain {
        service: &service,
        proxy: &proxy,
        hostname: "home-lab-blog-a1b2c3.internal",
        protocol: "http",
        scope: "internal",
        port: 8080,
        public_port: 443,
        managed: true,
    })
    .await?;

    edit(&app, &session, &blog, &proxy, &[])
        .await
        .assert_redirect_back_with_errors(&["port"]);
    // A target is an outside route's; a service's domain never leaves its service.
    edit(
        &app,
        &session,
        &blog,
        &proxy,
        &[("port", "9090"), ("target", "10.0.0.1:1")],
    )
    .await
    .assert_redirect();

    let now = ServiceDomain::find_or_fail(blog.id).await?;
    assert_eq!((now.port, now.target_host, now.managed), (9090, None, true));
    assert_eq!(now.hostname, blog.hostname);

    Ok(())
}

#[laravel::test]
async fn a_host_moves_to_another_proxy_and_its_dns_follows(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let (old, left) = proxy_on("old", "old.move.test", "203.0.113.13").await?;
    let (new, serves) = proxy_on("new", "new.move.test", "203.0.113.14").await?;
    let web = host(&old, "web.example.com", "http").await?;
    kept_record(&web).await?;
    let http = fake_cloudflare(true);

    edit(&app, &session, &web, &new, &[("target", "127.0.0.1:8080")])
        .await
        .assert_redirect();

    assert_eq!(ServiceDomain::find_or_fail(web.id).await?.proxy_id, new.id);
    assert!(serves.routes().contains("web.example.com"));
    assert!(!left.routes().contains("web.example.com"));
    http.assert_sent(|request| *request.method() == Method::PATCH && request.data()["content"] == "203.0.113.14");
    assert_eq!(ManagedDnsRecord::query().count().await?, 1);

    Ok(())
}

#[laravel::test]
async fn a_host_stays_where_it_was_when_the_other_proxy_or_dns_refuses_it(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let (old, _) = proxy_on("old", "old.stay.test", "203.0.113.15").await?;
    let (new, refuses) = proxy_on("new", "new.stay.test", "203.0.113.16").await?;
    let web = host(&old, "web.example.com", "http").await?;
    kept_record(&web).await?;
    let _http = fake_cloudflare(false);

    refuses.refuses_routes();
    edit(&app, &session, &web, &new, &[("target", "127.0.0.1:9999")])
        .await
        .assert_redirect();
    let now = ServiceDomain::find_or_fail(web.id).await?;
    assert_eq!((now.proxy_id, now.port), (old.id, 8080));

    refuses.takes_routes();
    edit(&app, &session, &web, &new, &[("target", "127.0.0.1:9999")])
        .await
        .assert_redirect();
    let now = ServiceDomain::find_or_fail(web.id).await?;
    assert_eq!((now.proxy_id, now.port), (old.id, 8080));
    assert!(!refuses.routes().contains("web.example.com"));

    Ok(())
}

#[laravel::test]
async fn a_host_cannot_take_what_another_one_has(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let (one, _) = proxy_on("one", "one.taken.test", "203.0.113.17").await?;
    let (two, _) = proxy_on("two", "two.taken.test", "203.0.113.18").await?;
    let web = host(&one, "web.example.com", "http").await?;
    host(&two, "web.example.com", "http").await?;
    let game = host(&one, "play.internal", "tcp").await?;
    let other = host(&one, "play.internal", "udp").await?;
    let nas = host(&one, "nas.lan", "http").await?;

    edit(&app, &session, &web, &two, &[("target", "127.0.0.1:8080")])
        .await
        .assert_redirect_back_with_errors(&["hostname"]);
    edit(&app, &session, &nas, &two, &[("target", "127.0.0.1:8080")])
        .await
        .assert_redirect_back_with_errors(&["hostname"]);
    // One .internal name can't lead to two proxies.
    edit(&app, &session, &game, &two, &[("target", "127.0.0.1:8080")])
        .await
        .assert_redirect_back_with_errors(&["proxy"]);
    edit(
        &app,
        &session,
        &game,
        &one,
        &[("target", "127.0.0.1:8080"), ("public_port", "443")],
    )
    .await
    .assert_redirect_back_with_errors(&["public_port"]);

    assert_eq!(ServiceDomain::find_or_fail(game.id).await?.public_port, 8080);
    assert_eq!(ServiceDomain::find_or_fail(other.id).await?.proxy_id, one.id);

    Ok(())
}

/// The hub and the proxy have the new setting, Cloudflare hasn't: saving it again has to send it.
#[laravel::test]
async fn what_dns_refused_is_sent_again_with_the_same_form(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let (proxy, server) = proxy_on("one", "again.test", "203.0.113.19").await?;
    let web = host(&proxy, "web.example.com", "http").await?;
    kept_record(&web).await?;
    let form = [("target", "127.0.0.1:8080"), ("proxied", "1")];

    {
        let _refuses = fake_cloudflare(false);
        edit(&app, &session, &web, &proxy, &form).await.assert_redirect();
        assert!(!ServiceDomain::find_or_fail(web.id).await?.proxied);
    }
    let http = fake_cloudflare(true);
    edit(&app, &session, &web, &proxy, &form).await.assert_redirect();
    http.assert_sent(|request| *request.method() == Method::PATCH && request.data()["proxied"] == true);
    assert!(ServiceDomain::find_or_fail(web.id).await?.proxied);

    // An SRV record names the port, so both go together.
    let game = host(&proxy, "play.example.com", "tcp").await?;
    let mut game = ServiceDomain::find_or_fail(game.id).await?;
    laravel::model::update!(game {
        srv_service: Some("minecraft")
    })
    .await?;
    kept_record_of(&game).await?;
    let form = [
        ("target", "127.0.0.1:8080"),
        ("public_port", "25565"),
        ("srv_service", "minecraft"),
    ];
    drop(http);
    {
        let _refuses = fake_cloudflare(false);
        edit(&app, &session, &game, &proxy, &form).await.assert_redirect();
        let page = app.get("/hosts").with_cookies_from(&session).await;
        let page = json!(page.assert_inertia().page());
        let said = page["flash"]["error"].as_str().unwrap();
        assert!(
            said.contains("It stays on port 8080 until DNS takes the new one."),
            "{said}"
        );
        assert!(!said.contains("as you set it") && !said.contains("25565"), "{said}");
        let now = ServiceDomain::find_or_fail(game.id).await?;
        assert_eq!((now.public_port, now.srv_service.as_deref()), (8080, Some("minecraft")));
        assert!(server.routes().contains(":8080/tcp") && !server.routes().contains(":25565/tcp"));
    }
    let _takes = fake_cloudflare(true);
    edit(&app, &session, &game, &proxy, &form).await.assert_redirect();
    assert_eq!(ServiceDomain::find_or_fail(game.id).await?.public_port, 25565);
    assert!(server.routes().contains(":25565/tcp"));

    Ok(())
}

/// A push takes its time, and the domain may be edited in another tab meanwhile.
#[laravel::test]
async fn what_dns_decides_leaves_a_newer_edit_alone(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    for (test, takes, address) in [("takes", true, "203.0.113.22"), ("refuses", false, "203.0.113.23")] {
        ManagedDnsRecord::query().delete().await?;
        DnsProvider::query().delete().await?;
        let (proxy, server) = proxy_on(test, &format!("{test}.meanwhile.test"), address).await?;
        let mut domain = host(
            &proxy,
            &format!("{test}.example.com"),
            if takes { "http" } else { "tcp" },
        )
        .await?;
        if !takes {
            laravel::model::update!(domain {
                srv_service: Some("minecraft")
            })
            .await?;
        }
        kept_record(&domain).await?;
        let _http = fake_cloudflare(takes);
        let form = match takes {
            true => vec![("target", "127.0.0.1:8080"), ("proxied", "1")],
            false => vec![
                ("target", "127.0.0.1:8080"),
                ("public_port", "25565"),
                ("srv_service", "minecraft"),
            ],
        };
        server.stall();
        let meanwhile = async {
            server.stalled().await;
            let row = ServiceDomain::query().filter(ServiceDomain::id.eq(domain.id));
            laravel::model::update!(row { port: 9090 }).await?;
            server.go_on();
            Ok::<_, laravel::Error>(())
        };
        let (answer, changed) = laravel::task::join!(edit(&app, &session, &domain, &proxy, &form), meanwhile);
        answer.assert_redirect();
        changed?;

        let now = ServiceDomain::find_or_fail(domain.id).await?;
        assert_eq!((now.port, now.proxied), (9090, takes), "{test}");
        assert_eq!(now.public_port, if takes { 443 } else { 8080 }, "{test}");
    }

    Ok(())
}

/// DNS would answer with both proxies, each of which has only one of the ports.
#[laravel::test]
async fn a_name_with_more_routes_never_leads_to_two_proxies(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let (one, _) = proxy_on("one", "one.split.test", "203.0.113.20").await?;
    let (two, _) = proxy_on("two", "two.split.test", "203.0.113.21").await?;
    let mut dns = one.clone();
    laravel::model::update!(dns { dns: true }).await?;
    for (name, port) in [("play.lan", 8080), ("play.example.com", 8081)] {
        let mut routes = Vec::new();
        for protocol in ["tcp", "udp"] {
            let mut route = host(&one, name, protocol).await?;
            laravel::model::update!(route { public_port: port }).await?;
            routes.push(route);
        }
        edit(&app, &session, &routes[0], &two, &[("target", "127.0.0.1:8080")])
            .await
            .assert_redirect_back_with_errors(&["proxy"]);
        for route in routes {
            assert_eq!(ServiceDomain::find_or_fail(route.id).await?.proxy_id, one.id, "{name}");
        }
    }

    Ok(())
}
