//! Which host names a service may get, who holds one, and which proxy serves it.

use app::models::{DnsProvider, ManagedDnsRecord, Project, Proxy, Server, Service, ServiceDomain, User};
use app::support::proxies::NameFor;
use app::support::{proxies, routing};
use hub_ops::proxy::Scope;
use laravel::http::client::{self, Request};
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

/// Port 1 on loopback refuses at once, so every SSH call fails fast instead of hanging.
async fn server(name: &str, wg_address: &str, public: Option<&str>) -> laravel::Result<Server> {
    create!(Server {
        name,
        host: "127.0.0.1",
        port: 1,
        username: "podman",
        public_key: "",
        wg_address: Some(wg_address),
        wg_endpoint: public,
    })
    .await
}

async fn service(project: &Project, server: &Server, name: &str) -> laravel::Result<Service> {
    create!(Service {
        project: project,
        server_id: Some(server.id),
        name,
        app_name: Service::app_name_for(name),
        compose: "services:\n  web:\n    image: docker.io/library/nginx:1.27\n    ports: ['8080:80', '5353:53/udp']\n",
    })
    .await
}

async fn outside_route(proxy: &Proxy, hostname: &str) -> laravel::Result<ServiceDomain> {
    create!(ServiceDomain {
        proxy: proxy,
        hostname,
        protocol: "http",
        scope: proxies::scope_for(hostname).slug(),
        port: 8080,
        public_port: 443,
        target_host: Some("127.0.0.1"),
    })
    .await
}

async fn cloudflare(name: &str) -> laravel::Result<DnsProvider> {
    create!(DnsProvider {
        name,
        kind: "cloudflare",
        token: name
    })
    .await
}

/// Cloudflare with these zones, `(name, status)`, in whichever account asks.
fn holds(zones: &'static [(&'static str, &'static str)]) -> client::HttpFake {
    holds_records(zones, &[])
}

/// The same with records somebody made there, `(type, name)`.
fn holds_records(
    zones: &'static [(&'static str, &'static str)],
    records: &'static [(&'static str, &'static str)],
) -> client::HttpFake {
    client::fake()
        .prevent_stray_requests()
        .with("api.cloudflare.com/*", move |request: &Request| {
            let found: Vec<_> = if request.url().to_string().contains("dns_records") {
                records
                    .iter()
                    .map(|(kind, name)| json!({ "id": "own", "name": name, "type": kind, "ttl": 1 }))
                    .collect()
            } else {
                zones
                    .iter()
                    .map(|(name, status)| json!({ "id": name.replace('.', ""), "name": name, "status": status }))
                    .collect()
            };
            let result = if *request.method() == laravel::http::Method::GET {
                json!(found)
            } else {
                let body: serde_json::Value = request.json().unwrap();
                json!({ "id": format!("rec-{}", body["name"]), "name": body["name"], "type": body["type"], "ttl": 1 })
            };
            json!({
                "success": true, "errors": [], "result": result,
                "result_info": { "page": 1, "total_pages": 1 },
            })
        })
}

fn refuses_the_token() -> client::HttpFake {
    client::fake().prevent_stray_requests().with(
        "api.cloudflare.com/*",
        client::response().status(401).json(json!({
            "success": false, "errors": [{ "code": 1000, "message": "Invalid API Token" }], "result": null,
        })),
    )
}

fn is_away() -> client::HttpFake {
    client::fake()
        .prevent_stray_requests()
        .with("api.cloudflare.com/*", client::response().status(502))
}

#[laravel::test]
async fn the_field_is_told_domains_claims_and_who_would_serve(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let vps = server("vps", "10.213.7.1", Some("203.0.113.10")).await?;
    let home = server("homelab", "10.213.7.2", None).await?;
    let on_vps = create!(Proxy { server: &vps }).await?;
    create!(Proxy {
        server: &home,
        lan_address: Some("192.168.1.5"),
        dns: true
    })
    .await?;
    let lab = create!(Project { name: "Lab" }).await?;
    let shop = create!(Project { name: "Shop" }).await?;
    let mut blog = service(&lab, &home, "Blog").await?;
    update!(blog {
        internal_host: Some("lab-blog-a1b2c3.internal".to_owned())
    })
    .await?;
    let wiki = service(&lab, &home, "Wiki").await?;
    let other_wiki = service(&shop, &home, "Wiki").await?;
    for (holder, hostname) in [(&wiki, "docs.linky.you"), (&other_wiki, "help.linky.you")] {
        create!(ServiceDomain {
            service: holder,
            proxy: &on_vps,
            hostname,
            protocol: "http",
            scope: "public",
            port: 8080,
            public_port: 443,
        })
        .await?;
    }
    outside_route(&on_vps, "nas.linky.you").await?;
    cloudflare("Main").await?;
    let _http = holds(&[("linky.you", "active"), ("new.example", "pending")]);

    let answer: serde_json::Value = app
        .get(format!("/hostnames?server={}&service={}", home.uuid, blog.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .json();

    assert_eq!(
        answer["domains"],
        json!([
            { "name": "linky.you", "cloudflare": true, "active": true, "remembered": false },
            { "name": "new.example", "cloudflare": true, "active": false, "remembered": false },
        ])
    );
    assert_eq!(answer["unread"], json!([]));
    assert_eq!(answer["local_dns"], true);
    assert_eq!(
        answer["claims"],
        json!([
            { "hostname": "docs.linky.you", "protocol": "http", "holder": "Wiki in Lab", "service": wiki.uuid },
            { "hostname": "help.linky.you", "protocol": "http", "holder": "Wiki in Shop", "service": other_wiki.uuid },
            { "hostname": "nas.linky.you", "protocol": "http", "holder": "an outside route", "service": null },
            { "hostname": "lab-blog-a1b2c3.internal", "protocol": null, "holder": "Blog", "service": blog.uuid },
        ])
    );
    assert_eq!(
        answer["serving"],
        json!({
            "public": { "server": "vps" },
            "lan": { "server": "homelab", "on_lan": true },
            "internal": { "server": "homelab" },
        })
    );
    assert_eq!(answer["ports"], json!(["8080:80", "5353:53/udp"]));

    // The hub's own machine isn't in the network here, and an outside route has no machine.
    let local: serde_json::Value = app
        .get("/hostnames?server=local")
        .with_cookies_from(&session)
        .await
        .json();
    let problem = local["serving"]["public"]["problem"].as_str().unwrap();
    assert!(problem.contains("WireGuard network"), "{problem}");
    let bare: serde_json::Value = app.get("/hostnames").with_cookies_from(&session).await.json();
    assert_eq!((&bare["serving"], &bare["ports"]), (&json!(null), &json!([])));
    app.get("/hostnames?server=nobody")
        .with_cookies_from(&session)
        .await
        .assert_status(404);

    Ok(())
}

#[laravel::test]
async fn an_account_that_does_not_answer_is_named_and_remembered(_app: Application) -> laravel::Result<()> {
    cloudflare("Main").await?;
    {
        let _http = is_away();
        let added = app::support::dns::added_domains().await?;
        assert!(added.domains.is_empty());
        assert!(!added.unread[0].remembered);
    }
    {
        let _http = holds(&[("linky.you", "active")]);
        app::support::dns::added_domains().await?;
    }
    let _http = is_away();

    let added = app::support::dns::added_domains().await?;

    assert_eq!(
        json!(added),
        json!({
            "domains": [{ "name": "linky.you", "cloudflare": true, "active": true, "remembered": true }],
            "unread": [{ "account": "Main", "remembered": true, "refused": false }],
        })
    );

    Ok(())
}

/// The server whose proxy serves a name, or why none does.
async fn serves(own: &Server, scope: Scope) -> laravel::Result<String> {
    Ok(match routing::proxy_for(Some(own.id), None, "", scope).await? {
        Ok(proxy) => Server::find_or_fail(proxy.server_id).await?.name,
        Err(problem) => problem,
    })
}

#[laravel::test]
async fn the_reach_and_the_machine_choose_the_proxy(_app: Application) -> laravel::Result<()> {
    use Scope::{Internal, Lan, Public};

    let app = server("app", "10.213.7.2", None).await?;
    for scope in [Public, Lan, Internal] {
        assert_eq!(
            serves(&app, scope).await?,
            "No proxy is installed yet. Install one under Proxies in Network."
        );
    }

    // One in a home network that the internet doesn't reach...
    let nas = server("nas", "10.213.7.3", None).await?;
    let mut on_nas = create!(Proxy { server: &nas }).await?;
    assert_eq!(
        serves(&app, Public).await?,
        "None of your proxies has a public address, so the internet can't reach this name."
    );
    assert_eq!(serves(&app, Lan).await?, "nas", "as an .internal name");
    assert_eq!(serves(&app, Internal).await?, "nas");

    // ...two on the internet, the later one on the gateway...
    let old_vps = server("old-vps", "10.213.7.4", Some("203.0.113.4")).await?;
    create!(Proxy { server: &old_vps }).await?;
    assert_eq!(serves(&app, Public).await?, "old-vps");
    let mut vps = server("vps", "10.213.7.1", Some("203.0.113.1")).await?;
    update!(vps { wg_gateway: true }).await?;
    create!(Proxy { server: &vps }).await?;
    assert_eq!(serves(&app, Public).await?, "vps");
    assert_eq!(serves(&app, Internal).await?, "vps");
    assert_eq!(serves(&app, Lan).await?, "vps");
    assert_eq!(serves(&old_vps, Public).await?, "old-vps");
    assert_eq!(serves(&nas, Public).await?, "vps", "its own has no public address");

    // ...a LAN address, then one with a DNS server beside it...
    update!(on_nas {
        lan_address: Some("192.168.1.3"),
        status: "failed"
    })
    .await?;
    assert_eq!(serves(&app, Lan).await?, "nas");
    let hub = server("hub", "10.213.7.5", None).await?;
    create!(Proxy {
        server: &hub,
        lan_address: Some("192.168.1.5"),
        dns: true
    })
    .await?;
    assert_eq!(serves(&app, Lan).await?, "hub");
    assert_eq!(serves(&nas, Lan).await?, "nas");

    // ...and one beside the service.
    create!(Proxy { server: &app }).await?;
    assert_eq!(serves(&app, Internal).await?, "app");
    assert_eq!(serves(&app, Lan).await?, "hub");

    Ok(())
}

#[laravel::test]
async fn a_home_server_added_by_a_local_name_is_not_on_the_internet(_app: Application) -> laravel::Result<()> {
    let mut vps = server("vps", "10.213.7.1", Some("203.0.113.1")).await?;
    update!(vps { wg_gateway: true }).await?;
    create!(Proxy { server: &vps }).await?;
    let mut home = server("home", "10.213.7.2", None).await?;
    create!(Proxy { server: &home }).await?;

    for (host, serving) in [
        ("homelab.lan", "vps"),
        ("nas", "vps"),
        ("homelab.local", "vps"),
        ("100.101.102.103", "vps"),
        ("home.tail1234.ts.net", "vps"),
        ("home.example.net", "home"),
        ("203.0.113.2", "home"),
    ] {
        update!(home { host }).await?;
        assert_eq!(serves(&home, Scope::Public).await?, serving, "{host}");
    }

    Ok(())
}

#[laravel::test]
async fn a_second_port_goes_where_the_name_is_served(_app: Application) -> laravel::Result<()> {
    let old = server("old", "10.213.7.1", Some("203.0.113.1")).await?;
    let near = server("near", "10.213.7.2", Some("203.0.113.2")).await?;
    let on_old = create!(Proxy { server: &old }).await?;
    let on_near = create!(Proxy { server: &near }).await?;
    let lab = create!(Project { name: "Lab" }).await?;
    let game = service(&lab, &near, "Game").await?;
    create!(ServiceDomain {
        service: &game,
        proxy: &on_old,
        hostname: "play.linky.you",
        protocol: "http",
        scope: "public",
        port: 8080,
        public_port: 443,
    })
    .await?;

    let proxy = async |hostname: &str| routing::proxy_for(Some(near.id), Some(&game), hostname, Scope::Public).await;

    assert_eq!(proxy("play.linky.you").await?.unwrap().id, on_old.id);
    assert_eq!(proxy("shop.linky.you").await?.unwrap().id, on_near.id);

    Ok(())
}

struct Lab {
    session: TestResponse,
    project: Project,
    vps: Server,
    home: Server,
    on_vps: Proxy,
    blog: Service,
}

/// A VPS on the internet and a home server without a proxy, which runs Blog.
async fn lab(app: &Application) -> laravel::Result<Lab> {
    let vps = server("vps", "10.213.7.1", Some("203.0.113.10")).await?;
    let home = server("homelab", "10.213.7.2", None).await?;
    let project = create!(Project { name: "Lab" }).await?;

    Ok(Lab {
        session: unlocked(app).await?,
        on_vps: create!(Proxy { server: &vps }).await?,
        blog: service(&project, &home, "Blog").await?,
        project,
        vps,
        home,
    })
}

impl Lab {
    async fn add(&self, app: &Application, service: &Service, hostname: &str, more: &[(&str, &str)]) -> TestResponse {
        let mut form = vec![("hostname", hostname), ("protocol", "http"), ("port", "8080")];
        form.retain(|(name, _)| !more.iter().any(|(other, _)| other == name));
        form.extend(more);

        app.post(format!("/services/{}/domains", service.uuid))
            .with_cookies_from(&self.session)
            .from("/projects")
            .form(form)
            .await
    }

    /// What the last change said, as the next page shows it.
    async fn told(&self, app: &Application) -> String {
        let page = app
            .get("/projects")
            .with_cookies_from(&self.session)
            .await
            .assert_inertia();

        json!(page.page())["flash"].to_string().replace('\\', "")
    }

    async fn edit(&self, app: &Application, hostname: &str, form: &[(&str, &str)]) -> laravel::Result<TestResponse> {
        Ok(app
            .put(format!("/service-domains/{}", named(hostname).await?.uuid))
            .with_cookies_from(&self.session)
            .from("/hosts")
            .form(form.to_vec())
            .await)
    }

    async fn refuses(&self, app: &Application, hostname: &str, reason: &str) {
        self.add(app, &self.blog, hostname, &[])
            .await
            .assert_invalid_messages(&[("hostname", reason)]);
    }
}

async fn named(hostname: &str) -> laravel::Result<ServiceDomain> {
    Ok(ServiceDomain::query()
        .filter(ServiceDomain::hostname.eq(hostname))
        .first()
        .await?
        .unwrap_or_else(|| panic!("{hostname} wasn't saved")))
}

#[laravel::test]
async fn a_name_must_be_under_an_added_domain_or_end_locally(app: Application) -> laravel::Result<()> {
    let lab = lab(&app).await?;
    lab.refuses(
        &app,
        "something.com",
        "No domain is added yet. Connect its DNS account under Public DNS in Network, or use a name ending in .lan, .home or .internal.",
    )
    .await;

    cloudflare("Main").await?;
    {
        let _http = is_away();
        lab.refuses(
            &app,
            "something.com",
            "Could not check something.com: Main did not answer. Try again.",
        )
        .await;
    }
    {
        let _http = refuses_the_token();
        lab.refuses(
            &app,
            "something.com",
            "Could not check something.com: Main refused the hub's token. Connect it again with a new one under Public DNS in Network.",
        )
        .await;
    }
    {
        let _http = holds(&[("linky.you", "active")]);
        for hostname in ["something.com", "notlinky.you"] {
            lab.refuses(
                &app,
                hostname,
                &format!(
                    "{hostname} is not under a domain you added. Use linky.you, or a name ending in .lan, .home or .internal."
                ),
            )
            .await;
        }
        // An app that is installed gets its .internal name by itself.
        let refused = proxies::check_new_name("something.com", NameFor::NewService).await;
        let refused = refused.unwrap_err().to_string();
        assert!(
            refused.contains("Use linky.you, or a name ending in .lan or .home."),
            "{refused}"
        );
        for hostname in ["linky", "a..linky.you", "*.linky.you"] {
            lab.refuses(&app, hostname, "Use a full hostname").await;
        }
        lab.refuses(&app, "nas.home.arpa", "Use .lan or .home").await;
        assert!(!ServiceDomain::query().exists().await?);

        for hostname in ["linky.you", "Sub.Examplepage.linky.you."] {
            lab.add(&app, &lab.blog, hostname, &[]).await.assert_valid(&[]);
        }
        assert_eq!(named("sub.examplepage.linky.you").await?.proxy_id, lab.on_vps.id);
    }

    // A name the service has from before the rule may get another port.
    create!(ServiceDomain {
        service: &lab.blog,
        proxy: &lab.on_vps,
        hostname: "blog.something.com",
        protocol: "http",
        scope: "public",
        port: 8080,
        public_port: 443,
    })
    .await?;
    let raw = [("protocol", "tcp"), ("port", "2525")];
    lab.add(&app, &lab.blog, "blog.something.com", &raw)
        .await
        .assert_valid(&[]);

    // What Main said last still counts while it is away.
    let _http = is_away();
    lab.add(&app, &lab.blog, "shop.linky.you", &[]).await.assert_valid(&[]);
    lab.refuses(&app, "something.com", "is not under a domain you added")
        .await;

    Ok(())
}

#[laravel::test]
async fn a_local_name_asks_no_dns_account(app: Application) -> laravel::Result<()> {
    let mut lab = lab(&app).await?;
    cloudflare("Main").await?;
    let http = is_away();
    lab.refuses(&app, "blog.lan", "no DNS server of the hub is on").await;

    // A DNS server without a home network answers machines in WireGuard.
    let on_vps = &mut lab.on_vps;
    update!(on_vps { dns: true }).await?;
    for hostname in ["blog.lan", "blog.home", "journal.internal"] {
        lab.add(&app, &lab.blog, hostname, &[]).await.assert_valid(&[]);
        assert_eq!(named(hostname).await?.proxy_id, lab.on_vps.id);
    }
    http.assert_nothing_sent();

    Ok(())
}

#[laravel::test]
async fn a_name_somebody_holds_names_its_holder(app: Application) -> laravel::Result<()> {
    let lab = lab(&app).await?;
    let on_home = create!(Proxy { server: &lab.home }).await?;
    let mut wiki = service(&lab.project, &lab.vps, "Wiki").await?;
    update!(wiki {
        internal_host: Some("lab-wiki-a1b2c3.internal".to_owned())
    })
    .await?;
    cloudflare("Main").await?;
    let _http = holds(&[("linky.you", "active")]);
    // On another proxy, and for another protocol.
    create!(ServiceDomain {
        service: &wiki,
        proxy: &on_home,
        hostname: "docs.linky.you",
        protocol: "tcp",
        scope: "public",
        port: 25,
        public_port: 25,
    })
    .await?;
    outside_route(&on_home, "nas.linky.you").await?;

    lab.refuses(&app, "docs.linky.you", "Wiki already uses docs.linky.you.")
        .await;
    lab.refuses(
        &app,
        "lab-wiki-a1b2c3.internal",
        "Wiki already uses lab-wiki-a1b2c3.internal.",
    )
    .await;
    lab.refuses(&app, "nas.linky.you", "An outside route already uses nas.linky.you.")
        .await;

    // Its own name may lead to a second port, but not twice to HTTPS.
    lab.add(&app, &lab.blog, "blog.linky.you", &[]).await.assert_valid(&[]);
    let raw = [("protocol", "tcp"), ("port", "2525")];
    lab.add(&app, &lab.blog, "blog.linky.you", &raw).await.assert_valid(&[]);
    lab.refuses(&app, "blog.linky.you", "blog.linky.you already answers on HTTPS.")
        .await;

    let route = async |proxy: &Proxy, hostname: &str, protocol: &str| {
        app.post(format!("/proxies/{}/routes", proxy.uuid))
            .with_cookies_from(&lab.session)
            .from("/hosts")
            .form([
                ("hostname", hostname),
                ("protocol", protocol),
                ("target", "127.0.0.1:9000"),
            ])
            .await
    };
    route(&lab.on_vps, "blog.linky.you", "http")
        .await
        .assert_invalid_messages(&[("hostname", "Blog already uses blog.linky.you.")]);
    route(&lab.on_vps, "nas.linky.you", "http")
        .await
        .assert_invalid_messages(&[("hostname", "An outside route already uses nas.linky.you.")]);
    route(&on_home, "nas.linky.you", "tcp").await.assert_valid(&[]);
    route(&lab.on_vps, "mail.something.com", "http").await.assert_valid(&[]);

    Ok(())
}

fn hub_at_its_own_name() -> Application {
    app::testing::configure()
        .with_env("APP_URL", "https://hub.rizzy.test")
        .create()
}

#[laravel::test(app = hub_at_its_own_name)]
async fn the_hubs_own_address_is_for_an_outside_route_only(_app: Application) -> laravel::Result<()> {
    let vps = server("vps", "10.213.7.1", Some("203.0.113.10")).await?;
    let proxy = create!(Proxy { server: &vps }).await?;
    let own = "hub.rizzy.test";
    let name = async |wanted_by| proxies::check_new_name(own, wanted_by).await;

    let refused = name(proxies::NameFor::NewService).await.unwrap_err().to_string();
    assert!(refused.contains("the hub's own address"), "{refused}");
    assert_eq!(name(proxies::NameFor::OutsideRoute(&proxy)).await?, own);

    Ok(())
}

#[laravel::test]
async fn a_chosen_internal_name_stands_beside_the_hubs_own(app: Application) -> laravel::Result<()> {
    let lab = lab(&app).await?;
    let hub = app.config().section::<app::config::hub::Hub>().clone();

    lab.add(&app, &lab.blog, "journal.internal", &[])
        .await
        .assert_valid(&[]);
    let chosen = named("journal.internal").await?;
    assert_eq!((chosen.scope.as_str(), chosen.managed), ("internal", false));

    assert!(proxies::ensure_internal(&hub, &lab.blog).await?.is_some());
    assert!(proxies::ensure_internal(&hub, &lab.blog).await?.is_none());
    let own = proxies::internal_host(&lab.blog).await?;
    assert!(named(&own).await?.managed);

    app.delete(format!("/service-domains/{}", chosen.uuid))
        .with_cookies_from(&lab.session)
        .await
        .assert_redirect();
    assert_eq!(ServiceDomain::query().count().await?, 1);

    // Somebody who picks the hub's name before the first deploy gets that one.
    let wiki = service(&lab.project, &lab.home, "Wiki").await?;
    let own = proxies::internal_host(&wiki).await?;
    lab.add(&app, &wiki, &own, &[]).await.assert_valid(&[]);
    assert!(proxies::ensure_internal(&hub, &wiki).await?.is_none());
    assert!(!named(&own).await?.managed);

    // As a raw port it is no address for links, so the one on HTTPS still comes.
    let mail = service(&lab.project, &lab.home, "Mail").await?;
    let own = proxies::internal_host(&mail).await?;
    lab.add(&app, &mail, &own, &[("protocol", "tcp"), ("port", "2525")])
        .await
        .assert_valid(&[]);
    assert!(proxies::ensure_internal(&hub, &mail).await?.is_some());
    assert!(proxies::ensure_internal(&hub, &mail).await?.is_none());
    assert_eq!(
        app::support::agents::link_address(&mail).await?,
        Some(format!("https://{own}"))
    );

    Ok(())
}

#[laravel::test]
async fn names_of_the_engines_are_nobodys(app: Application) -> laravel::Result<()> {
    let lab = lab(&app).await?;

    for hostname in [
        "host.containers.internal",
        "host.docker.internal",
        "a.gateway.docker.internal",
    ] {
        let reason = format!("{hostname} means the machine itself to Podman and Docker. Use another name.");
        lab.refuses(&app, hostname, &reason).await;
        app.post(format!("/proxies/{}/routes", lab.on_vps.uuid))
            .with_cookies_from(&lab.session)
            .from("/hosts")
            .form([
                ("hostname", hostname),
                ("protocol", "http"),
                ("target", "127.0.0.1:9000"),
            ])
            .await
            .assert_invalid_messages(&[("hostname", &reason)]);
    }
    lab.add(&app, &lab.blog, "docker.internal", &[])
        .await
        .assert_invalid(&["hostname"]);
    lab.add(&app, &lab.blog, "mydocker.internal", &[])
        .await
        .assert_valid(&[]);

    Ok(())
}

#[laravel::test]
async fn an_edit_keeps_the_proxy_of_a_domain(app: Application) -> laravel::Result<()> {
    let lab = lab(&app).await?;
    lab.add(&app, &lab.blog, "journal.internal", &[])
        .await
        .assert_valid(&[]);
    let domain = named("journal.internal").await?;
    let near = create!(Proxy { server: &lab.home }).await?;

    // Nobody chooses the proxy of a service's domain, not even by asking for one.
    app.put(format!("/service-domains/{}", domain.uuid))
        .with_cookies_from(&lab.session)
        .from("/hosts")
        .form([("port", "9090".to_owned()), ("proxy", near.uuid.to_string())])
        .await
        .assert_valid(&[]);

    let now = named("journal.internal").await?;
    assert_eq!((now.port, now.proxy_id), (9090, lab.on_vps.id));

    Ok(())
}

#[laravel::test]
async fn links_go_by_the_name_that_stays_and_people_by_the_one_that_opens(app: Application) -> laravel::Result<()> {
    let lab = lab(&app).await?;
    let hub = app.config().section::<app::config::hub::Hub>().clone();

    for (key, image, page, url) in [
        (
            "authentik",
            "ghcr.io/goauthentik/server:2026.11.0",
            "/sso",
            "providers.0.url",
        ),
        (
            "grafana",
            "docker.io/grafana/grafana:12.0.0",
            "/apps/grafana",
            "app.installs.0.url",
        ),
    ] {
        let service = create!(Service {
            project: &lab.project,
            server_id: Some(lab.home.id),
            name: key,
            app_name: Service::app_name_for(key),
            compose: format!("services:\n  server:\n    image: {image}\n    ports: ['9000:9000']\n"),
        })
        .await?;
        for (hostname, scope) in [
            (format!("a-{key}.internal"), "internal"),
            (format!("b-{key}.lan"), "lan"),
            (format!("z-{key}.linky.you"), "public"),
        ] {
            create!(ServiceDomain {
                service: &service,
                proxy: &lab.on_vps,
                hostname,
                protocol: "http",
                scope,
                port: 9000,
                public_port: 443,
            })
            .await?;
        }
        proxies::ensure_internal(&hub, &service).await?;

        let own = proxies::internal_host(&service).await?;
        assert_eq!(
            app::support::agents::link_address(&service).await?,
            Some(format!("https://{own}"))
        );
        app.get(page)
            .with_cookies_from(&lab.session)
            .await
            .assert_inertia()
            .equals(url, format!("https://z-{key}.linky.you/"));
    }

    Ok(())
}

#[laravel::test]
async fn a_port_is_kept_as_the_pair_the_compose_file_publishes(app: Application) -> laravel::Result<()> {
    let lab = lab(&app).await?;
    for (hostname, protocol, typed, pair, missing) in [
        ("one.internal", "http", "8080:80", (8080, 80), None),
        ("two.internal", "http", "8080", (8080, 80), None),
        ("three.internal", "http", "3000", (3000, 3000), Some("\"3000:3000\"")),
        ("four.internal", "tcp", "4000:40", (4000, 40), Some("\"4000:40\"")),
    ] {
        lab.add(&app, &lab.blog, hostname, &[("protocol", protocol), ("port", typed)])
            .await
            .assert_valid(&[]);
        let saved = named(hostname).await?;
        assert_eq!((saved.port, saved.container_port), (pair.0, Some(pair.1)), "{hostname}");
        let told = lab.told(&app).await;
        assert_eq!(
            told.contains("The Compose file doesn't publish"),
            missing.is_some(),
            "{told}"
        );
        assert!(told.contains(missing.unwrap_or_default()), "{told}");
    }
    for (typed, problem) in [
        ("8080:3000", "The Compose file publishes 8080:80."),
        ("web", "Enter a port such as 8080, or a pair such as 8080:80."),
        ("70000", "Enter a port such as 8080"),
        ("0", "Enter a port such as 8080"),
        ("", "required"),
    ] {
        lab.add(&app, &lab.blog, "five.internal", &[("port", typed)])
            .await
            .assert_invalid_messages(&[("port", problem)]);
    }

    lab.edit(&app, "one.internal", &[("port", "8080:81")])
        .await?
        .assert_invalid_messages(&[("port", "The Compose file publishes 8080:80.")]);
    lab.edit(&app, "three.internal", &[("port", "3000:30")])
        .await?
        .assert_valid(&[]);
    let three = named("three.internal").await?;
    assert_eq!((three.port, three.container_port), (3000, Some(30)));

    // One from before the hub kept both ports shows what the Compose file says.
    let mut old = named("two.internal").await?;
    update!(old { container_port: None }).await?;
    app.get(format!("/services/{}?tab=domains", lab.blog.uuid))
        .with_cookies_from(&lab.session)
        .await
        .assert_inertia()
        .equals("domains.3.domain.hostname", "two.internal")
        .equals("domains.3.domain.container_port", 80)
        .equals("domains.3.on_lan", json!(null));
    app.get("/hosts")
        .with_cookies_from(&lab.session)
        .await
        .assert_inertia()
        .equals("hosts.3.container_port", 80);

    Ok(())
}

#[laravel::test]
async fn a_pair_follows_the_compose_file(app: Application) -> laravel::Result<()> {
    let lab = lab(&app).await?;
    lab.add(&app, &lab.blog, "blog.internal", &[("port", "8080:80")])
        .await
        .assert_valid(&[]);
    let shows = async |container: u16| {
        app.get(format!("/services/{}?tab=domains", lab.blog.uuid))
            .with_cookies_from(&lab.session)
            .await
            .assert_inertia()
            .equals("domains.0.domain.container_port", container);
        app.get("/hosts")
            .with_cookies_from(&lab.session)
            .await
            .assert_inertia()
            .equals("hosts.0.container_port", container);
    };
    let publish = async |ports: &str| -> laravel::Result<()> {
        let mut blog = Service::find_or_fail(lab.blog.id).await?;
        update!(blog {
            compose: format!("services:\n  web:\n    image: docker.io/library/nginx:1.27\n    ports: [{ports}]\n")
        })
        .await
        .map(drop)
    };
    shows(80).await;

    publish("'8080:3000'").await?;
    shows(3000).await;
    lab.edit(&app, "blog.internal", &[("port", "8080:3000")])
        .await?
        .assert_valid(&[]);
    assert_eq!(named("blog.internal").await?.container_port, Some(3000));

    // What the file doesn't say stays as it was typed.
    publish("'9090:90'").await?;
    shows(3000).await;

    Ok(())
}

#[laravel::test]
async fn a_port_on_an_address_the_proxy_does_not_reach_is_told(app: Application) -> laravel::Result<()> {
    let mut lab = lab(&app).await?;
    let blog = &mut lab.blog;
    update!(blog {
        compose: "services:\n  web:\n    image: docker.io/library/nginx:1.27\n    ports: ['192.168.1.5:8080:80', '10.213.7.2:8081:81', '0.0.0.0:8082:82', '[::]:8083:83']\n"
            .to_owned()
    })
    .await?;

    lab.add(&app, &lab.blog, "blog.internal", &[]).await.assert_valid(&[]);
    let told = lab.told(&app).await;
    assert!(
        told.contains("The Compose file publishes 8080 on 192.168.1.5 only, where the proxy can't reach it. Add \"8080:80\" under ports and deploy."),
        "{told}"
    );
    assert_eq!(named("blog.internal").await?.container_port, Some(80));
    for (hostname, port) in [("b.internal", "8081"), ("c.internal", "8082")] {
        lab.add(&app, &lab.blog, hostname, &[("port", port)])
            .await
            .assert_valid(&[]);
        let told = lab.told(&app).await;
        assert!(!told.contains("The Compose file"), "{told}");
    }
    // Both engines open that for IPv6 alone, and the proxy comes over IPv4.
    lab.add(&app, &lab.blog, "d.internal", &[("port", "8083")])
        .await
        .assert_valid(&[]);
    let told = lab.told(&app).await;
    assert!(told.contains("The Compose file publishes 8083 on [::] only"), "{told}");

    let answer: serde_json::Value = app
        .get(format!("/hostnames?service={}", lab.blog.uuid))
        .with_cookies_from(&lab.session)
        .await
        .json();
    assert_eq!(
        answer["ports"],
        json!(["8081:81", "8082:82", "192.168.1.5:8080:80", "[::]:8083:83"])
    );

    Ok(())
}

#[laravel::test]
async fn a_lan_name_says_whether_a_lan_device_reaches_it(app: Application) -> laravel::Result<()> {
    let mut lab = lab(&app).await?;
    let on_vps = &mut lab.on_vps;
    update!(on_vps { dns: true }).await?;
    lab.add(&app, &lab.blog, "blog.lan", &[]).await.assert_valid(&[]);
    let shown = async |on_lan: bool| {
        app.get(format!("/services/{}?tab=domains", lab.blog.uuid))
            .with_cookies_from(&lab.session)
            .await
            .assert_inertia()
            .equals("domains.0.on_lan", on_lan);
    };
    shown(false).await;

    let mut on_vps = Proxy::find_or_fail(lab.on_vps.id).await?;
    update!(on_vps {
        lan_address: Some("192.168.1.5")
    })
    .await?;
    shown(true).await;

    Ok(())
}

#[laravel::test]
async fn cloudflare_stands_only_before_a_name_it_holds(app: Application) -> laravel::Result<()> {
    let lab = lab(&app).await?;
    cloudflare("Main").await?;
    let _http = holds(&[("linky.you", "active")]);
    let proxied = [("proxied", "1")];

    lab.add(&app, &lab.blog, "blog.linky.you", &proxied)
        .await
        .assert_valid(&[]);
    assert!(named("blog.linky.you").await?.proxied);
    lab.add(&app, &lab.blog, "blog.internal", &proxied)
        .await
        .assert_valid(&[]);
    assert!(!named("blog.internal").await?.proxied);
    app.post(format!("/proxies/{}/routes", lab.on_vps.uuid))
        .with_cookies_from(&lab.session)
        .from("/hosts")
        .form([
            ("hostname", "mail.something.com"),
            ("protocol", "http"),
            ("target", "127.0.0.1:9000"),
            ("proxied", "1"),
        ])
        .await
        .assert_valid(&[]);
    let mail = named("mail.something.com").await?;
    assert!(!mail.proxied, "no account holds it");

    // Nor later, when the person keeps its record.
    app.put(format!("/service-domains/{}", mail.uuid))
        .with_cookies_from(&lab.session)
        .from("/hosts")
        .form([("target", "127.0.0.1:9000"), ("proxied", "1")])
        .await
        .assert_invalid_messages(&[("proxied", "You keep this name's DNS record yourself")]);
    let blog = named("blog.linky.you").await?;
    assert!(
        ManagedDnsRecord::query()
            .filter(ManagedDnsRecord::owner.eq(blog.dns_owner()))
            .exists()
            .await?
    );

    Ok(())
}

async fn keeps_record(hostname: &str) -> laravel::Result<bool> {
    ManagedDnsRecord::query()
        .filter(ManagedDnsRecord::owner.eq(named(hostname).await?.dns_owner()))
        .exists()
        .await
}

#[laravel::test]
async fn a_name_added_while_cloudflare_was_away_gets_its_record_later(app: Application) -> laravel::Result<()> {
    const ZONES: &[(&str, &str)] = &[("linky.you", "active")];
    let lab = lab(&app).await?;
    cloudflare("Main").await?;
    {
        let _http = holds(ZONES);
        app::support::dns::added_domains().await?;
    }
    let cloud = [("port", "8080:80"), ("proxied", "1")];
    let missing = async |hostname: &str| -> laravel::Result<serde_json::Value> {
        let answer: serde_json::Value = app
            .get(format!("/hostnames?domain={}", named(hostname).await?.uuid))
            .with_cookies_from(&lab.session)
            .await
            .json();
        Ok(answer["lacks_record"].clone())
    };
    {
        let _http = is_away();
        for hostname in ["blog.linky.you", "shop.linky.you", "own.linky.you", "x.wild.linky.you"] {
            lab.add(&app, &lab.blog, hostname, &[("proxied", "1")])
                .await
                .assert_valid(&[]);
            let told = lab.told(&app).await;
            assert!(
                told.contains("Main did not answer, so there is no record for"),
                "{told}"
            );
            assert!(told.contains("Cloudflare stays off until then"), "{told}");
            assert!(!named(hostname).await?.proxied);
        }

        lab.edit(&app, "blog.linky.you", &cloud)
            .await?
            .assert_invalid_messages(&[("proxied", "Main did not answer, so Cloudflare can't be set now.")]);
        assert_eq!(missing("blog.linky.you").await?, false);
    }

    let _http = holds_records(
        ZONES,
        &[
            ("A", "own.linky.you"),
            ("CNAME", "*.wild.linky.you"),
            ("TXT", "blog.linky.you"),
        ],
    );
    assert_eq!(missing("blog.linky.you").await?, true);
    lab.edit(&app, "blog.linky.you", &cloud).await?.assert_valid(&[]);
    assert!(named("blog.linky.you").await?.proxied);
    assert!(keeps_record("blog.linky.you").await?);
    assert_eq!(missing("blog.linky.you").await?, false);

    // Saving it as it is makes the record too.
    lab.edit(&app, "shop.linky.you", &cloud[..1]).await?.assert_valid(&[]);
    assert!(!named("shop.linky.you").await?.proxied);
    assert!(keeps_record("shop.linky.you").await?);

    // A record somebody made there is theirs, one for every name included.
    for hostname in ["own.linky.you", "x.wild.linky.you"] {
        assert_eq!(missing(hostname).await?, false);
        lab.edit(&app, hostname, &cloud)
            .await?
            .assert_invalid_messages(&[("proxied", "You keep this name's DNS record yourself")]);
        lab.edit(&app, hostname, &cloud[..1]).await?.assert_valid(&[]);
        assert!(!keeps_record(hostname).await?);
    }

    Ok(())
}

#[laravel::test]
async fn two_forms_sent_at_once_cannot_both_get_a_name(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let vps = server("vps", "10.213.7.1", Some("203.0.113.1")).await?;
    create!(Proxy { server: &vps }).await?;
    let lab = create!(Project { name: "Lab" }).await?;
    let (blog, wiki) = (service(&lab, &vps, "Blog").await?, service(&lab, &vps, "Wiki").await?);
    let add = |service: &Service, hostname: String, protocol: &'static str| {
        app.post(format!("/services/{}/domains", service.uuid))
            .with_cookies_from(&session)
            .form([
                ("hostname", hostname),
                ("protocol", protocol.to_owned()),
                ("port", "8080".to_owned()),
            ])
    };

    for round in 0..12 {
        let name = format!("name-{round}.internal");
        tokio::join!(add(&blog, name.clone(), "http"), add(&wiki, name.clone(), "http"));
        // A double click.
        let twice = format!("twice-{round}.internal");
        tokio::join!(add(&blog, twice.clone(), "http"), add(&blog, twice.clone(), "http"));

        for name in [name, twice] {
            let holders = ServiceDomain::query()
                .filter(ServiceDomain::hostname.eq(name.as_str()))
                .count()
                .await?;
            assert_eq!(holders, 1, "{name}");
        }
    }

    Ok(())
}

#[laravel::test]
async fn a_name_the_proxy_did_not_take_is_said_to_be_added(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let vps = server("vps", "10.213.7.1", Some("203.0.113.1")).await?;
    create!(Proxy { server: &vps }).await?;
    let lab = create!(Project { name: "Lab" }).await?;
    let blog = service(&lab, &vps, "Blog").await?;
    let page = format!("/services/{}", blog.uuid);

    app.post(format!("{page}/domains"))
        .with_cookies_from(&session)
        .from(&page)
        .form([("hostname", "blog.internal"), ("protocol", "http"), ("port", "8080")])
        .await
        .assert_redirect();

    let shown = app.get(&page).with_cookies_from(&session).await;
    let inertia = shown.assert_inertia();
    let page = inertia.page();
    let said = page.flash["error"].as_str().unwrap();
    assert!(
        said.starts_with("Added blog.internal, but the proxy on vps could not be updated: ")
            && said.contains("press Push config")
            && !said.contains("Warning: ")
            && !said.contains("`ssh` failed"),
        "{said}"
    );
    let row = &page.props["domains"][0];
    assert_eq!(row["proxy_status"], "failed");
    assert!(row["proxy_reason"].is_string(), "{row}");

    Ok(())
}
