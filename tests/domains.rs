use app::models::{Certificate, DnsProvider, ManagedDnsRecord, Project, Proxy, Server, Service, ServiceDomain, User};
use app::support::dns::{self, RecordInput, Zone};
use laravel::http::Method;
use laravel::http::client::{self, Request};
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};

const ZONE: &str = "023e105f4ecef8ad9ca31a8372d0c353";
const RECORD: &str = "372e67954025e0ba6aaa6d586b9e0b59";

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

async fn cloudflare() -> laravel::Result<DnsProvider> {
    create!(DnsProvider {
        name: "Main",
        kind: "cloudflare",
        token: "cf-token"
    })
    .await
}

fn ok(result: serde_json::Value) -> serde_json::Value {
    json!({ "success": true, "errors": [], "messages": [], "result": result })
}

fn zone() -> serde_json::Value {
    json!({ "id": ZONE, "name": "example.com", "status": "active" })
}

fn record(name: &str, record_type: &str) -> serde_json::Value {
    json!({
        "id": RECORD, "name": name, "type": record_type, "content": "x",
        "ttl": 1, "proxied": false, "proxiable": record_type == "A",
    })
}

/// Answers like Cloudflare for one zone: reads, creates, updates and deletes all succeed.
fn fake_cloudflare() -> client::HttpFake {
    client::fake()
        .prevent_stray_requests()
        .with("api.cloudflare.com/*", |request: &Request| {
            let url = request.url();
            match *request.method() {
                Method::GET if url.contains("/dns_records") => json!({
                    "success": true, "errors": [], "result": [record("web.example.com", "A")],
                    "result_info": { "page": 1, "total_pages": 1 },
                }),
                Method::GET if url.contains("/zones?") => json!({
                    "success": true, "errors": [], "result": [zone()],
                    "result_info": { "page": 1, "total_pages": 1 },
                }),
                Method::GET => ok(zone()),
                Method::DELETE => ok(json!({ "id": RECORD })),
                _ => {
                    let body: serde_json::Value = request.json().unwrap();
                    ok(record(body["name"].as_str().unwrap(), body["type"].as_str().unwrap()))
                }
            }
        })
}

#[laravel::test]
async fn connecting_cloudflare_checks_the_token_first(app: Application) -> laravel::Result<()> {
    let unlock = unlocked(&app).await?;
    let http = fake_cloudflare();

    app.post("/domains/providers")
        .with_cookies_from(&unlock)
        .form([("name", "Main"), ("kind", "cloudflare"), ("token", " cf-token ")])
        .await
        .assert_redirect_to("/domains");

    http.assert_sent(|request| request.has_header("authorization", "Bearer cf-token"));
    let provider = DnsProvider::query().first().await?.expect("saved");
    assert_eq!(*provider.token, "cf-token");
    app.assert_database_missing("dns_providers", json!({ "token": "cf-token" }))
        .await;

    Ok(())
}

#[laravel::test]
async fn a_refused_token_is_not_saved(app: Application) -> laravel::Result<()> {
    let unlock = unlocked(&app).await?;
    let _http = client::fake().with(
        "api.cloudflare.com/*",
        client::response().status(403).json(json!({
            "success": false, "errors": [{ "code": 9109, "message": "Invalid access token" }], "result": null,
        })),
    );

    app.post("/domains/providers")
        .with_cookies_from(&unlock)
        .from("/domains")
        .form([("name", "Main"), ("kind", "cloudflare"), ("token", "nope")])
        .await
        .assert_redirect_back_with_errors(&["token"]);
    app.assert_database_count("dns_providers", 0).await;

    Ok(())
}

#[laravel::test]
async fn other_registrars_are_not_wired_up_yet(app: Application) -> laravel::Result<()> {
    let unlock = unlocked(&app).await?;
    let http = client::fake();

    app.post("/domains/providers")
        .with_cookies_from(&unlock)
        .from("/domains")
        .form([("name", "Shop"), ("kind", "namecheap"), ("token", "x")])
        .await
        .assert_redirect_back_with_errors(&["kind"]);
    http.assert_nothing_sent();

    Ok(())
}

#[laravel::test]
async fn the_panel_lists_zones_and_records(app: Application) -> laravel::Result<()> {
    let unlock = unlocked(&app).await?;
    let provider = cloudflare().await?;
    let _http = fake_cloudflare();

    let page = app.get("/domains").with_cookies_from(&unlock).await.assert_inertia();
    page.component("Domains/Index")
        .equals("accounts.0.name", "Main")
        .missing("accounts.0.token")
        .deferred("default", &["zones"]);
    page.load_deferred_props()
        .await
        .equals("zones.0.account", provider.uuid.to_string())
        .equals("zones.0.zones.0.name", "example.com")
        .equals("zones.0.error", json!(null));

    app.get(format!("/domains/{}/zones/{ZONE}", provider.uuid))
        .with_cookies_from(&unlock)
        .await
        .assert_inertia()
        .component("Domains/Zone")
        .equals("records.0.name", "web.example.com")
        .equals("records.0.proxiable", true);

    Ok(())
}

#[laravel::test]
async fn a_zone_that_cannot_be_read_keeps_its_name(app: Application) -> laravel::Result<()> {
    let unlock = unlocked(&app).await?;
    let provider = cloudflare().await?;
    let show = async || {
        app.get(format!("/domains/{}/zones/{ZONE}", provider.uuid))
            .with_cookies_from(&unlock)
            .await
            .assert_inertia()
    };
    let refuses = || {
        client::fake().with(
            "api.cloudflare.com/*",
            client::response()
                .status(502)
                .json(json!({ "success": false, "errors": [], "result": null })),
        )
    };

    let http = refuses();
    show()
        .await
        .equals("zone", json!(null))
        .equals("zone_name", json!(null));
    drop(http);

    let http = fake_cloudflare();
    let page = app.get("/domains").with_cookies_from(&unlock).await.assert_inertia();
    page.load_deferred_props().await;
    drop(http);

    let _http = refuses();
    show()
        .await
        .equals("zone", json!(null))
        .equals("zone_name", "example.com")
        .satisfies("error", |error: String| !error.is_empty());

    Ok(())
}

#[laravel::test]
async fn an_account_with_an_error_and_every_certificate_stay_visible(app: Application) -> laravel::Result<()> {
    let unlock = unlocked(&app).await?;
    let provider = cloudflare().await?;
    let vps = create!(Server {
        name: "vps",
        host: "127.0.0.1",
        port: 1,
        username: "podman",
        public_key: ""
    })
    .await?;
    let proxy = create!(Proxy { server: &vps }).await?;
    let held = |name: &str| (name.to_owned(), Some(Timestamp::now() + (90 * 24).hours()));
    for (kind, (name, expires_at), domains, error) in [
        (
            "wildcard",
            ("*.example.com".to_owned(), None),
            "*.example.com,example.com",
            Some("refused"),
        ),
        ("account", held("acme-account"), "", None),
        ("local", held(&format!("local:{}", proxy.id)), "mail.lan,nas.lan", None),
    ] {
        create!(Certificate {
            name: name,
            kind: kind,
            domains: domains,
            cert_pem: if expires_at.is_some() { "BEGIN PEM" } else { "" },
            key_pem: "",
            expires_at: expires_at,
            error: error,
        })
        .await?;
    }
    let _http = client::fake().with(
        "api.cloudflare.com/*",
        client::response().status(403).json(json!({
            "success": false, "errors": [{ "code": 9109, "message": "Invalid access token" }], "result": null,
        })),
    );

    let page = app.get("/domains").with_cookies_from(&unlock).await.assert_inertia();
    page.has_count("accounts", 1)
        .has_count("certificates", 2)
        .equals("certificates.0.names.0", "*.example.com")
        .equals("certificates.0.state", "failed")
        .equals("certificates.0.error", "refused")
        .equals("certificates.1.server.name", "vps")
        .equals("certificates.1.state", "valid")
        .has_count("certificates.1.names", 2)
        .missing("certificates.1.cert_pem");
    page.load_deferred_props()
        .await
        .equals("zones.0.account", provider.uuid.to_string())
        .satisfies("zones.0.error", |error: String| error.contains("Invalid access token"));

    Ok(())
}

#[laravel::test]
async fn a_record_the_hub_keeps_names_its_service(app: Application) -> laravel::Result<()> {
    let unlock = unlocked(&app).await?;
    let provider = cloudflare().await?;
    let vps = create!(Server {
        name: "vps",
        host: "127.0.0.1",
        port: 1,
        username: "podman",
        public_key: ""
    })
    .await?;
    let proxy = create!(Proxy { server: &vps }).await?;
    let project = create!(Project { name: "Home lab" }).await?;
    let service = create!(Service {
        project: &project,
        name: "Blog",
        app_name: "blog",
        compose: "services: {}"
    })
    .await?;
    let domain = create!(ServiceDomain {
        service_id: Some(service.id),
        proxy: &proxy,
        hostname: "web.example.com",
        protocol: "http",
        scope: "public",
        port: 80,
        public_port: 443,
    })
    .await?;
    create!(ManagedDnsRecord {
        dns_provider: &provider,
        zone_id: ZONE,
        record_id: RECORD,
        name: "web.example.com",
        record_type: "A",
        owner: domain.dns_owner(),
    })
    .await?;
    let _http = fake_cloudflare();

    app.get(format!("/domains/{}/zones/{ZONE}", provider.uuid))
        .with_cookies_from(&unlock)
        .await
        .assert_inertia()
        .equals("managed.0.record_id", RECORD)
        .equals("managed.0.owner", "the service Blog")
        .equals("managed.0.service", service.uuid.to_string());

    Ok(())
}

#[laravel::test]
async fn relative_names_are_qualified_and_txt_is_never_proxied(app: Application) -> laravel::Result<()> {
    let unlock = unlocked(&app).await?;
    let provider = cloudflare().await?;
    let http = fake_cloudflare();

    app.post(format!("/domains/{}/zones/{ZONE}/records", provider.uuid))
        .with_cookies_from(&unlock)
        .json(json!({ "type": "TXT", "name": "_acme", "content": "token", "proxied": true }))
        .await
        .assert_redirect();

    http.assert_sent(|request| {
        let body = request.data();
        *request.method() == Method::POST
            && body["name"] == "_acme.example.com"
            && body.get("proxied").is_none()
            && body["ttl"] == 1
    });

    Ok(())
}

#[laravel::test]
async fn srv_records_send_their_parts(app: Application) -> laravel::Result<()> {
    let unlock = unlocked(&app).await?;
    let provider = cloudflare().await?;
    let http = fake_cloudflare();

    app.post(format!("/domains/{}/zones/{ZONE}/records", provider.uuid))
        .with_cookies_from(&unlock)
        .json(json!({
            "type": "SRV", "name": "_minecraft._tcp.play", "content": "mc.example.com",
            "priority": 0, "weight": 5, "port": 25565,
        }))
        .await
        .assert_redirect();

    http.assert_sent(|request| {
        let body = request.data();
        *request.method() == Method::POST
            && body["data"] == json!({ "priority": 0, "weight": 5, "port": 25565, "target": "mc.example.com" })
            && body.get("content").is_none()
    });

    Ok(())
}

#[laravel::test]
async fn an_edit_leaves_the_comment_at_cloudflare_alone(app: Application) -> laravel::Result<()> {
    let unlock = unlocked(&app).await?;
    let provider = cloudflare().await?;
    let http = fake_cloudflare();

    app.put(format!("/domains/{}/zones/{ZONE}/records/{RECORD}", provider.uuid))
        .with_cookies_from(&unlock)
        .form([
            ("type", "A"),
            ("name", "www.example.com.example.com"),
            ("content", "203.0.113.7"),
        ])
        .await
        .assert_redirect();

    // PUT replaces the whole record, and a comment that is sent as null is erased.
    http.assert_not_sent(|request| *request.method() == Method::PUT);
    http.assert_sent(|request| {
        let body = request.data();
        *request.method() == Method::PATCH
            && request.url().ends_with(RECORD)
            && body["name"] == "www.example.com.example.com"
            && body.get("comment").is_none()
    });

    Ok(())
}

#[laravel::test]
async fn a_record_the_provider_refuses_goes_back_to_its_form(app: Application) -> laravel::Result<()> {
    let unlock = unlocked(&app).await?;
    let provider = cloudflare().await?;
    let _http = client::fake().with("api.cloudflare.com/*", |request: &Request| match *request.method() {
        Method::GET => client::response().json(ok(zone())),
        _ => client::response().status(400).json(json!({
            "success": false, "errors": [{ "code": 81058, "message": "An identical record already exists." }],
            "result": null,
        })),
    });
    let records = format!("/domains/{}/zones/{ZONE}/records", provider.uuid);
    let form = [("type", "A"), ("name", "web"), ("content", "203.0.113.7")];
    let refused = [("record", "An identical record already exists. (81058)")];

    app.post(&records)
        .with_cookies_from(&unlock)
        .form(form)
        .await
        .assert_invalid_messages(&refused);
    app.put(format!("{records}/{RECORD}"))
        .with_cookies_from(&unlock)
        .form(form)
        .await
        .assert_invalid_messages(&refused);

    Ok(())
}

#[laravel::test]
async fn hub_owned_records_cannot_be_edited_by_hand(app: Application) -> laravel::Result<()> {
    let unlock = unlocked(&app).await?;
    let provider = cloudflare().await?;
    create!(ManagedDnsRecord {
        dns_provider: &provider,
        zone_id: ZONE,
        record_id: RECORD,
        name: "web.example.com",
        record_type: "A",
        owner: "project:1",
    })
    .await?;
    let http = fake_cloudflare();

    app.delete(format!("/domains/{}/zones/{ZONE}/records/{RECORD}", provider.uuid))
        .with_cookies_from(&unlock)
        .await
        .assert_redirect();

    app.put(format!("/domains/{}/zones/{ZONE}/records/{RECORD}", provider.uuid))
        .with_cookies_from(&unlock)
        .form([("type", "A"), ("name", "web"), ("content", "203.0.113.7")])
        .await
        .assert_invalid(&["record"]);

    http.assert_not_sent(|request| [Method::DELETE, Method::PATCH].contains(request.method()));

    Ok(())
}

#[laravel::test]
async fn claimed_records_are_tracked_and_released(_app: Application) -> laravel::Result<()> {
    let provider = cloudflare().await?;
    let http = fake_cloudflare();
    let zone = Zone {
        id: ZONE.into(),
        name: "example.com".into(),
        status: "active".into(),
    };
    let input = RecordInput {
        record_type: "A".into(),
        name: "web".into(),
        content: "203.0.113.7".into(),
        ttl: 1,
        proxied: true,
        priority: None,
        srv: None,
        comment: None,
    };

    let managed = dns::claim(&provider, &zone, &input, "project:7").await?;

    assert_eq!(managed.name, "web.example.com");
    http.assert_sent(|request| {
        let body = request.data();
        body["proxied"] == true && body["comment"] == "Managed by Rizzy Hub (project:7)"
    });

    dns::release_all("project:7").await?;

    http.assert_sent(|request| *request.method() == Method::DELETE && request.url().ends_with(RECORD));
    assert!(ManagedDnsRecord::query().first().await?.is_none());

    Ok(())
}

/// While a domain moves from one account to another both have it.
#[laravel::test]
async fn of_two_accounts_with_one_zone_the_active_one_keeps_the_records(_app: Application) -> laravel::Result<()> {
    let _http = client::fake()
        .prevent_stray_requests()
        .with("api.cloudflare.com/*", |request: &Request| {
            let is_active = request.header("authorization") == Some("Bearer new");
            let status = if is_active { "active" } else { "pending" };
            json!({
                "success": true, "errors": [],
                "result": [{ "id": status, "name": "example.com", "status": status }],
                "result_info": { "page": 1, "total_pages": 1 },
            })
        });

    for names in [["Old", "Young"], ["Young", "Old"]] {
        DnsProvider::query().delete().await?;
        for (name, token) in names.into_iter().zip(["old", "new"]) {
            create!(DnsProvider {
                name,
                kind: "cloudflare",
                token
            })
            .await?;
        }

        let found = dns::find_zone("web.example.com").await?.ok().flatten();
        assert_eq!(found.expect("a zone").1.id, "active", "{names:?}");
        assert!(dns::added_domains().await?.domains[0].active);
    }

    Ok(())
}
