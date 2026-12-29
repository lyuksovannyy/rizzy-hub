//! Where `.lan`, `.home` and `.internal` names lead and what serves them, against a stand-in for
//! `ssh`.

use app::config::hub::Hub;
use app::models::{Deployment, HeldPorts, Project, Proxy, Server, Service, ServiceDomain, User};
use app::support::proxy_removals::{self, Way};
use app::support::{databases, proxies, proxy_ports, routing};
use hub_ops::Engine;
use hub_ops::proxy::Scope;
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

mod fake_ssh;

use fake_ssh::FakeServer;

fn hub(app: &Application) -> Hub {
    app.config().section::<Hub>().clone()
}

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

/// A proxy on a machine of its own, `test` keeping the servers of different tests apart.
async fn proxy_on(
    name: &str,
    test: &str,
    wg_address: &str,
    lan_address: Option<&str>,
) -> laravel::Result<(Proxy, FakeServer)> {
    let fake = FakeServer::new(&format!("{name}-{test}.local-names.test"));
    let server = create!(Server {
        name,
        host: &fake.host,
        port: 22,
        username: "podman",
        public_key: "",
        wg_address: Some(wg_address),
    })
    .await?;

    Ok((
        create!(Proxy {
            server: &server,
            lan_address
        })
        .await?,
        fake,
    ))
}

async fn route(proxy: &Proxy, hostname: &str, protocol: &str, port: i64) -> laravel::Result<ServiceDomain> {
    create!(ServiceDomain {
        proxy: proxy,
        hostname,
        protocol,
        scope: proxies::scope_for(hostname).slug(),
        port: 8080,
        public_port: if protocol == "http" { 443 } else { port },
        target_host: Some("127.0.0.1"),
    })
    .await
}

#[laravel::test]
async fn a_raw_lan_port_listens_on_private_addresses_only(app: Application) -> laravel::Result<()> {
    let (mut home, at_home) = proxy_on("home", "binds", "10.213.7.2", Some("192.168.1.5")).await?;
    let (mut vps, on_vps) = proxy_on("vps", "binds", "10.213.7.1", None).await?;
    for proxy in [&home, &vps] {
        route(proxy, "play.lan", "tcp", 25565).await?;
        route(proxy, "talk.home", "udp", 9987).await?;
    }

    proxies::sync(&hub(&app), &mut home).await?.unwrap();
    let told = at_home.routes();
    for address in [
        "192.168.1.5:25565/tcp",
        "10.213.7.2:25565/tcp",
        "192.168.1.5:9987/udp",
        "10.213.7.2:9987/udp",
    ] {
        assert!(told.contains(&format!("address: {address}")), "{address}: {told}");
    }

    // A VPS has no home network, and the internet is on its other address...
    proxies::sync(&hub(&app), &mut vps).await?.unwrap();
    let told = on_vps.routes();
    assert!(told.contains("address: 10.213.7.1:25565/tcp"), "{told}");
    assert!(told.contains("address: 10.213.7.1:9987/udp"), "{told}");
    assert!(!told.contains("address: :25565") && !told.contains("address: :9987"));

    Ok(())
}

#[laravel::test]
async fn a_raw_port_without_any_address_is_left_out_with_a_note(app: Application) -> laravel::Result<()> {
    let fake = FakeServer::new("bare.local-names.test");
    let server = create!(Server {
        name: "bare",
        host: &fake.host,
        port: 22,
        username: "podman",
        public_key: "",
    })
    .await?;
    let mut proxy = create!(Proxy { server: &server }).await?;
    route(&proxy, "play.lan", "tcp", 25565).await?;
    route(&proxy, "web.example.com", "http", 443).await?;

    let notes = proxies::sync(&hub(&app), &mut proxy).await?.unwrap();

    assert!(notes.contains("! play.lan isn't served on port 25565"), "{notes}");
    assert!(fake.routes().contains("web.example.com"));
    assert!(!fake.routes().contains("25565"));

    Ok(())
}

/// What the DNS server beside `proxy` answers, as `address name` lines: WireGuard, then the LAN.
async fn answered(proxy: &Proxy) -> laravel::Result<(Vec<String>, Vec<String>)> {
    let lines = |answers: Vec<(std::net::Ipv4Addr, String)>| {
        let mut lines: Vec<String> = answers.iter().map(|(ip, name)| format!("{ip} {name}")).collect();
        lines.sort();
        lines
    };
    let dns = proxies::answers_for(&Proxy::find_or_fail(proxy.id).await?).await?;

    Ok((lines(dns.wireguard), lines(dns.lan)))
}

#[laravel::test]
async fn whoever_asks_gets_an_address_they_can_reach(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let (mut home, at_home) = proxy_on("home", "asker", "10.213.7.2", Some("192.168.1.5")).await?;
    let (nas, _) = proxy_on("nas", "asker", "10.213.7.3", Some("192.168.1.9")).await?;
    let (cabin, _) = proxy_on("cabin", "asker", "10.213.7.4", Some("192.168.50.5")).await?;
    let (vps, _) = proxy_on("vps", "asker", "10.213.7.1", None).await?;
    for proxy in [&home, &cabin, &vps] {
        let mut proxy = proxy.clone();
        update!(proxy { dns: true }).await?;
    }
    home.refresh().await?;
    route(&home, "blog.lan", "http", 443).await?;
    route(&nas, "films.home", "http", 443).await?;
    route(&cabin, "stove.lan", "http", 443).await?;
    route(&vps, "wiki.lan", "http", 443).await?;
    route(&vps, "wiki.internal", "http", 443).await?;

    // The WireGuard side is the same everywhere: every proxy listens there...
    let on_wireguard = [
        "10.213.7.1 wiki.internal",
        "10.213.7.1 wiki.lan",
        "10.213.7.2 blog.lan",
        "10.213.7.3 films.home",
        "10.213.7.4 stove.lan",
    ];
    // ...and on a home network a name leads to the proxy that serves it when that is there, else to
    // the server's own proxy, which passes it on.
    for (proxy, on_lan) in [
        (
            &home,
            vec![
                "192.168.1.5 blog.lan",
                "192.168.1.5 stove.lan",
                "192.168.1.5 wiki.lan",
                "192.168.1.9 films.home",
            ],
        ),
        (
            &cabin,
            vec![
                "192.168.50.5 blog.lan",
                "192.168.50.5 films.home",
                "192.168.50.5 stove.lan",
                "192.168.50.5 wiki.lan",
            ],
        ),
        (&vps, vec![]),
    ] {
        let (wireguard, lan) = answered(proxy).await?;
        assert_eq!(wireguard, on_wireguard);
        assert_eq!(lan, on_lan);
    }
    for proxy in [&home, &nas, &vps] {
        assert!(proxies::is_on_lan(proxy).await?);
    }

    proxies::sync(&hub(&app), &mut home).await?.unwrap();
    let told = at_home.routes();
    assert!(
        told.contains("bind 192.168.1.5\n    hosts /etc/coredns/zone/hosts-lan"),
        "{told}"
    );

    let page = app.get("/local-dns").with_cookies_from(&session).await.assert_inertia();
    page.has_count("names", 5)
        .equals("names.0.hostname", "blog.lan")
        .equals("names.0.address", "10.213.7.2")
        .equals("names.0.lan.0.server", "home")
        .equals("names.0.lan.0.address", "192.168.1.5")
        .equals("names.0.lan.1.server", "cabin")
        .equals("names.0.lan.1.address", "192.168.50.5")
        .equals("names.3.hostname", "wiki.internal")
        .has_count("names.3.lan", 0);

    Ok(())
}

#[laravel::test]
async fn a_dns_server_that_did_not_hear_of_a_name_is_named(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let (home, _) = proxy_on("home", "missed", "10.213.7.2", Some("192.168.1.5")).await?;
    let (mut nas, at_nas) = proxy_on("nas", "missed", "10.213.7.3", Some("192.168.1.9")).await?;
    update!(nas { dns: true }).await?;
    at_nas.refuses_routes();
    let add = async |hostname: &str| {
        app.post(format!("/proxies/{}/routes", home.uuid))
            .with_cookies_from(&session)
            .from("/proxies")
            .form([
                ("hostname", hostname),
                ("protocol", "http"),
                ("target", "127.0.0.1:8080"),
            ])
            .await
    };

    add("blog.lan").await.assert_redirect_to("/proxies");
    let page = app.get("/proxies").with_cookies_from(&session).await;
    let page = serde_json::json!(page.assert_inertia().page());
    let said = page["flash"]["error"].as_str().unwrap_or_default();
    assert!(
        said.starts_with("home now routes blog.lan.\nnas's DNS server didn't take the new names: "),
        "{page}"
    );
    app.assert_database_has("service_domains", serde_json::json!({ "hostname": "blog.lan" }))
        .await;

    let mut home = home.clone();
    app.put(format!("/proxies/{}", home.uuid))
        .with_cookies_from(&session)
        .from("/proxies")
        .form([("lan_address", "10.213.7.2")])
        .await
        .assert_redirect_back_with_errors(&["lan_address"]);
    home.refresh().await?;
    assert_eq!(home.lan_address.as_deref(), Some("192.168.1.5"));

    Ok(())
}

#[laravel::test]
async fn a_second_home_network_is_passed_on_to_the_first(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let (home, at_home) = proxy_on("home", "relay", "10.213.7.2", Some("192.168.1.5")).await?;
    let (mut cabin, in_the_cabin) = proxy_on("cabin", "relay", "10.213.7.4", None).await?;
    let films = route(&home, "films.lan", "http", 443).await?;
    let play = route(&home, "play.lan", "tcp", 25565).await?;
    let clash = route(&home, "clash.lan", "tcp", 2222).await?;
    route(&home, "wiki.internal", "http", 443).await?;
    route(&cabin, "own.example.com", "tcp", 2222).await?;

    // Both sides hear of it, the one that serves the names first.
    for (path, form) in [
        (
            format!("/proxies/{}", cabin.uuid),
            vec![("lan_address", "192.168.50.5")],
        ),
        (format!("/local-dns/{}", cabin.uuid), vec![("dns", "1")]),
    ] {
        app.put(path)
            .with_cookies_from(&session)
            .form(form)
            .await
            .assert_redirect();
    }
    cabin.refresh().await?;
    assert!(cabin.dns);
    assert!(
        at_home.routes().contains("trustedIPs:\n      - 10.213.7.4"),
        "{}",
        at_home.routes()
    );
    let told = in_the_cabin.routes();
    let relay = |domain: &ServiceDomain| format!("relay-{}:", domain.id);
    assert!(
        told.contains(&relay(&films)) && told.contains("address: 10.213.7.2:443"),
        "{told}"
    );
    assert!(told.contains(&relay(&play)) && told.contains("address: 192.168.50.5:25565/tcp"));
    assert!(!told.contains("HostSNI(`wiki.internal`)"));

    // Its own route keeps its port, which costs the other one and nothing else.
    assert!(!told.contains(&relay(&clash)));
    assert_eq!(cabin.status, "running");
    let detail = cabin.status_detail.clone().unwrap_or_default();
    assert!(
        detail.contains("! clash.lan isn't passed on to cabin's network: port 2222 is taken there"),
        "{detail}"
    );
    let (_, lan) = answered(&cabin).await?;
    assert_eq!(lan, ["192.168.50.5 films.lan", "192.168.50.5 play.lan"]);
    app.get("/local-dns")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals("names.0.hostname", "clash.lan")
        .equals("names.0.lan.0.address", serde_json::Value::Null)
        .equals("names.0.lan.0.reason", "port 2222 is taken there");

    // Something else answers on that port over WireGuard, and nobody is let through to it.
    let mut home = home.clone();
    update!(home {
        off_wireguard: Some(HeldPorts {
            domains: vec![play.id],
            ..HeldPorts::default()
        })
    })
    .await?;
    proxies::sync(&hub(&app), &mut cabin).await?.unwrap();
    assert!(!in_the_cabin.routes().contains(&relay(&play)));
    assert!(in_the_cabin.routes().contains(&relay(&films)));
    // The next push finds out anew.
    proxies::sync(&hub(&app), &mut home).await?.unwrap();
    let held = home.off_wireguard.clone().unwrap();
    assert!(held.domains.is_empty() && held.opened.unwrap().contains(&(play.id, 25565)));

    // Once it passes nothing on, nobody believes it any more.
    app.put(format!("/local-dns/{}", cabin.uuid))
        .with_cookies_from(&session)
        .form([("dns_upstream", "1.1.1.1")])
        .await
        .assert_redirect();
    assert!(!at_home.routes().contains("trustedIPs"));
    assert!(!in_the_cabin.routes().contains("relay-"));

    Ok(())
}

/// A service on the machine of `proxy`, with one of its names there.
async fn served(proxy: &Proxy, hostname: &str, protocol: &str) -> laravel::Result<ServiceDomain> {
    let project = create!(Project { name: "Lab" }).await?;
    let service = create!(Service {
        project: &project,
        server_id: Some(proxy.server_id),
        name: hostname,
        app_name: Service::app_name_for(hostname),
        compose: "services: {}\n",
    })
    .await?;
    let mut domain = route(proxy, hostname, protocol, 25565).await?;
    update!(domain {
        service_id: Some(service.id),
        target_host: None::<String>,
    })
    .await?;

    Ok(domain)
}

#[laravel::test]
async fn removing_a_proxy_moves_its_names_first(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let (old, left) = proxy_on("old", "rehome", "10.213.7.2", Some("192.168.1.5")).await?;
    let (mut vps, on_vps) = proxy_on("vps", "rehome", "10.213.7.1", None).await?;
    let (nas, at_nas) = proxy_on("nas", "rehome", "10.213.7.3", Some("192.168.1.9")).await?;
    let mut public = Server::find_or_fail(vps.server_id).await?;
    update!(public {
        wg_endpoint: Some("203.0.113.10"),
        wg_gateway: true
    })
    .await?;
    update!(vps { dns: true }).await?;
    let blog = served(&old, "blog.lan", "http").await?;
    let play = served(&old, "play.lan", "tcp").await?;
    let web = served(&old, "web.example.com", "http").await?;
    // One name with two routes has to arrive whole.
    let game = served(&old, "game.internal", "http").await?;
    let port = served(&old, "game.internal", "tcp").await?;
    let remove = async || {
        app.delete(format!("/proxies/{}", old.uuid))
            .with_cookies_from(&session)
            .from("/proxies")
            .await
            .assert_redirect_to("/proxies");
        let page = app.get("/proxies").with_cookies_from(&session).await;
        serde_json::json!(page.assert_inertia().page())
    };

    // What only this machine reaches can't go anywhere by itself, and nothing moves until then.
    let nested = route(&old, "router.lan", "http", 443).await?;
    let page = remove().await;
    let said = page["flash"]["error"].as_str().unwrap_or_default();
    assert_eq!(
        said,
        "Outside routes are reached from this machine: router.lan. Move or remove them first."
    );
    assert_eq!(page["props"]["proxies"][0]["kept_by"], said);
    assert_eq!(ServiceDomain::find_or_fail(blog.id).await?.proxy_id, old.id);
    nested.delete().await?;

    // One that refuses its share keeps the old proxy there.
    at_nas.refuses_routes();
    let page = remove().await;
    let said = page["flash"]["error"].as_str().unwrap_or_default();
    assert!(
        said.contains("blog.lan can't move to nas: Nothing was changed"),
        "{said}"
    );
    assert_eq!(ServiceDomain::find_or_fail(blog.id).await?.proxy_id, old.id);
    assert!(Proxy::find(old.id).await?.is_some());
    at_nas.takes_routes();

    let page = remove().await;
    let said = page["flash"]["toast"].as_str().unwrap_or_default();
    assert!(said.starts_with("Proxy removed.\n"), "{page}");
    assert!(said.contains("nas now routes blog.lan."), "{said}");
    assert!(said.contains("vps now routes web.example.com."), "{said}");
    assert!(said.contains("point it at 203.0.113.10 yourself"), "{said}");
    assert!(Proxy::find(old.id).await?.is_none());
    for (domain, proxy) in [(&blog, &nas), (&play, &nas), (&web, &vps), (&game, &vps), (&port, &vps)] {
        let now = ServiceDomain::find_or_fail(domain.id).await?;
        assert_eq!(now.proxy_id, proxy.id, "{} on {}", now.hostname, now.protocol);
        assert_eq!((now.port, now.public_port), (domain.port, domain.public_port));
    }
    assert!(at_nas.routes().contains("Host(`blog.lan`)"));
    assert!(on_vps.routes().contains("Host(`web.example.com`)"));
    assert!(
        on_vps.routes().contains("10.213.7.3 blog.lan"),
        "its DNS server leads there"
    );
    assert!(!left.routes().contains("Host(`blog.lan`)"));

    Ok(())
}

#[laravel::test]
async fn a_name_no_other_proxy_can_serve_keeps_its_proxy(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let (old, fake) = proxy_on("old", "stuck", "10.213.7.2", Some("192.168.1.5")).await?;
    let (nas, _) = proxy_on("nas", "stuck", "10.213.7.3", None).await?;
    let mut home = Server::find_or_fail(nas.server_id).await?;
    update!(home {
        wg_endpoint: Some("192.168.1.9")
    })
    .await?;
    let web = served(&old, "web.example.com", "http").await?;
    // Nothing would lead to it on a proxy without a home network or a DNS server.
    served(&old, "blog.lan", "http").await?;
    let kept_by =
        "No other proxy can serve blog.lan, web.example.com. Remove it there first, or install another proxy.";

    for path in ["proxies", "lost-proxies"] {
        app.delete(format!("/{path}/{}", old.uuid))
            .with_cookies_from(&session)
            .from("/proxies")
            .await
            .assert_redirect_to("/proxies");
        let page = app.get("/proxies").with_cookies_from(&session).await;
        let page = serde_json::json!(page.assert_inertia().page());
        assert_eq!(page["flash"]["error"], kept_by, "{path}");
        assert_eq!(page["props"]["proxies"][0]["kept_by"], kept_by);
    }
    assert!(Proxy::find(old.id).await?.is_some());

    // A server that is gone for good is forgotten once its names have another place.
    fake.goes_down();
    update!(home {
        wg_endpoint: Some("203.0.113.10")
    })
    .await?;
    let mut nas = nas;
    update!(nas { dns: true }).await?;
    app.delete(format!("/lost-proxies/{}", old.uuid))
        .with_cookies_from(&session)
        .from("/proxies")
        .await
        .assert_redirect_to("/proxies");
    assert!(Proxy::find(old.id).await?.is_none());
    assert_eq!(ServiceDomain::find_or_fail(web.id).await?.proxy_id, nas.id);

    Ok(())
}

/// What the page says about the last action.
async fn said(app: &Application, session: &TestResponse, kind: &str) -> String {
    let page = app.get("/proxies").with_cookies_from(session).await;
    let page = serde_json::json!(page.assert_inertia().page());

    page["flash"][kind]
        .as_str()
        .unwrap_or_else(|| panic!("no {kind}: {}", page["flash"]))
        .to_owned()
}

async fn remove(app: &Application, session: &TestResponse, proxy: &Proxy) {
    app.delete(format!("/proxies/{}", proxy.uuid))
        .with_cookies_from(session)
        .from("/proxies")
        .await
        .assert_redirect_to("/proxies");
}

/// A proxy `old` that can go, `nas` for its local names, and `vps` with a DNS server and the
/// internet.
async fn three_proxies(test: &str) -> laravel::Result<[(Proxy, FakeServer); 3]> {
    let old = proxy_on("old", test, "10.213.7.2", Some("192.168.1.5")).await?;
    let nas = proxy_on("nas", test, "10.213.7.3", Some("192.168.1.9")).await?;
    let mut vps = proxy_on("vps", test, "10.213.7.1", None).await?;
    for (proxy, endpoint) in [(&nas.0, "192.168.1.9"), (&vps.0, "203.0.113.10")] {
        let mut server = Server::find_or_fail(proxy.server_id).await?;
        update!(server {
            wg_endpoint: Some(endpoint)
        })
        .await?;
    }
    let row = &mut vps.0;
    update!(row { dns: true }).await?;

    Ok([old, nas, vps])
}

#[laravel::test]
async fn a_port_that_is_taken_keeps_every_name_where_it_is(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let [(old, _), (nas, _), _] = three_proxies("taken").await?;
    let blog = served(&old, "a.lan", "http").await?;
    served(&old, "b.lan", "tcp").await?;
    let mut game = route(&nas, "game.lan", "tcp", 25565).await?;
    let kept_by =
        "b.lan can't move to nas: TCP port 25565 serves game.lan there. Change or remove one of the two first.";

    app.get("/proxies")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals("proxies.0.kept_by", kept_by);
    remove(&app, &session, &old).await;
    assert_eq!(said(&app, &session, "error").await, kept_by);
    assert_eq!(ServiceDomain::find_or_fail(blog.id).await?.proxy_id, old.id);

    update!(game { public_port: 25566 }).await?;
    remove(&app, &session, &old).await;
    assert!(said(&app, &session, "toast").await.starts_with("Proxy removed.\n"));

    Ok(())
}

#[laravel::test]
async fn a_removal_held_back_halfway_leaves_no_name_between_two_proxies(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let [(old, at_old), (nas, _), (mut vps, on_vps)] = three_proxies("halfway").await?;
    let blog = served(&old, "a.lan", "http").await?;
    // Goes second, to a proxy that refuses it.
    let web = served(&old, "web.example.com", "http").await?;
    update!(vps { dns: false }).await?;
    let (mut dns, at_dns) = proxy_on("dns", "halfway", "10.213.7.5", None).await?;
    update!(dns { dns: true }).await?;
    proxies::sync(&hub(&app), &mut old.clone()).await?.unwrap();
    assert!(at_old.routes().contains("Host(`a.lan`)"));
    on_vps.refuses_routes();

    remove(&app, &session, &old).await;

    let error = said(&app, &session, "error").await;
    assert!(error.starts_with("web.example.com can't move to vps: "), "{error}");
    assert!(error.contains("nas now routes a.lan."), "{error}");
    assert_eq!(ServiceDomain::find_or_fail(blog.id).await?.proxy_id, nas.id);
    assert_eq!(ServiceDomain::find_or_fail(web.id).await?.proxy_id, old.id);
    // Whoever asks is led to where the name went, and the old one keeps what is still its own.
    assert!(at_dns.routes().contains("10.213.7.3 a.lan"), "{}", at_dns.routes());
    assert!(!at_old.routes().contains("Host(`a.lan`)"));
    assert!(at_old.routes().contains("Host(`web.example.com`)"));
    assert!(!proxies::is_leaving(&Proxy::find_or_fail(old.id).await?));

    Ok(())
}

#[laravel::test]
async fn nothing_new_goes_to_a_proxy_that_is_being_removed(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let [(old, at_old), (nas, _), (_, on_vps)] = three_proxies("leaving").await?;
    let blog = served(&old, "blog.lan", "http").await?;
    let service = Service::find_or_fail(blog.service_id.unwrap()).await?;
    on_vps.stall();

    let removal = {
        let (hub, old) = (hub(&app), old.clone());
        laravel::task::spawn(async move { proxy_removals::remove(&hub, &old, Way::Stop).await })
    };
    // The name is served at its new place, and the DNS server is just being told...
    on_vps.stalled().await;
    assert!(!at_old.commands().contains("--remove"), "it stops last");
    app.get("/proxies")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals("proxies.0.kept_by", "It is being removed.");
    app.post(format!("/proxies/{}/routes", old.uuid))
        .with_cookies_from(&session)
        .from("/proxies")
        .form([
            ("hostname", "new.lan"),
            ("protocol", "http"),
            ("target", "127.0.0.1:8080"),
        ])
        .await
        .assert_redirect_back_with_errors(&["hostname"]);
    // Its own machine's proxy is on its way out, so a new name of the service goes past it.
    let next = routing::proxy_for(service.server_id, Some(&service), "new.lan", Scope::Lan).await?;
    assert_eq!(next.unwrap().id, nas.id);
    let (again, failed) = proxy_removals::remove(&hub(&app), &old, Way::Stop).await?;
    assert_eq!((again.as_str(), failed), ("This proxy is being removed already.", true));
    // One that slipped in before all that is moved like the others.
    let late = served(&old, "late.lan", "http").await?;

    on_vps.go_on();
    let (report, failed) = removal.await??;
    assert!(!failed, "{report}");
    assert!(report.contains("nas now routes late.lan."), "{report}");
    assert!(at_old.commands().contains("--remove"));
    assert_eq!(ServiceDomain::find_or_fail(late.id).await?.proxy_id, nas.id);
    assert!(Proxy::find(old.id).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn a_dns_server_that_missed_a_move_or_a_change_is_named(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let [(old, _), (nas, _), (_, on_vps)] = three_proxies("deaf").await?;
    let play = served(&old, "play.lan", "tcp").await?;
    on_vps.refuses_routes();
    let deaf = "vps's DNS server didn't take the new names: ";

    app.put(format!("/service-domains/{}", play.uuid))
        .with_cookies_from(&session)
        .from("/proxies")
        .form([("port", "8080"), ("public_port", "25570")])
        .await
        .assert_redirect_to("/proxies");
    let error = said(&app, &session, "error").await;
    assert!(error.starts_with("old routes play.lan as you set it.\n"), "{error}");
    assert!(error.contains(deaf), "{error}");

    remove(&app, &session, &old).await;
    let error = said(&app, &session, "error").await;
    assert!(error.starts_with("Proxy removed.\nnas now routes play.lan."), "{error}");
    assert_eq!(error.matches(deaf).count(), 1, "{error}");
    assert_eq!(ServiceDomain::find_or_fail(play.id).await?.proxy_id, nas.id);

    Ok(())
}

/// What `service` published when it was last deployed, whatever became of it since.
async fn was_deployed(service: &Service, compose: &str) -> laravel::Result<()> {
    create!(Deployment {
        service_id: service.id,
        server_id: service.server_id,
        action: "deploy",
        status: "succeeded",
        compose: Some(compose),
    })
    .await
    .map(drop)
}

#[laravel::test]
async fn a_port_has_one_holder_on_a_machine(app: Application) -> laravel::Result<()> {
    let (mut home, at_home) = proxy_on("home", "ports", "10.213.7.2", Some("192.168.1.5")).await?;
    route(&home, "db.lan", "tcp", 5432).await?;
    let project = create!(Project { name: "Lab" }).await?;
    let publishing = "services:\n  db:\n    image: x\n    ports: ['5432:5432']\n";
    let service = create!(Service {
        project: &project,
        server_id: Some(home.server_id),
        name: "Records",
        app_name: "records",
        compose: publishing,
    })
    .await?;
    let refusals = async || proxy_ports::refusals(&service, &service.stack()?).await;
    let refusal = "Port 5432 on home belongs to the proxy, for db.lan. Write 5433:5432 under ports of db.";

    // Before a push nobody has the port, and a service that was never deployed has no claim to it.
    assert!(refusals().await?.is_empty());
    proxies::sync(&hub(&app), &mut home).await?.unwrap();
    assert!(at_home.routes().contains("address: 10.213.7.2:5432/tcp"));
    assert_eq!(refusals().await?, [refusal]);
    assert_eq!(
        databases::free_port(Engine::Postgres, service.server_id).await?,
        Ok(5433)
    );

    // One that was there first keeps it, stopped or not.
    was_deployed(&service, publishing).await?;
    let notes = proxies::sync(&hub(&app), &mut home).await?.unwrap();
    assert!(
        notes.contains("! db.lan answers on the LAN only: Records publishes TCP port 5432 on the WireGuard address"),
        "{notes}"
    );
    assert!(at_home.routes().contains("address: 192.168.1.5:5432/tcp"));
    assert!(!at_home.routes().contains("10.213.7.2:5432"));
    assert!(refusals().await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_port_a_stopped_service_let_go_is_served_on_wireguard(app: Application) -> laravel::Result<()> {
    let (mut home, at_home) = proxy_on("home", "let-go", "10.213.7.2", Some("192.168.1.5")).await?;
    route(&home, "db.lan", "tcp", 5432).await?;
    let project = create!(Project { name: "Lab" }).await?;
    let publishing = "services:\n  db:\n    image: x\n    ports: ['5432:5432']\n";
    let mut blog = create!(Service {
        project: &project,
        server_id: Some(home.server_id),
        name: "Blog",
        app_name: "blog",
        compose: publishing,
    })
    .await?;
    let on_wireguard = "address: 10.213.7.2:5432/tcp";
    let stop = async || {
        create!(Deployment {
            service: &blog,
            server_id: blog.server_id,
            action: "stop",
            status: "succeeded",
        })
        .await
    };

    was_deployed(&blog, publishing).await?;
    stop().await?;
    let notes = proxies::sync(&hub(&app), &mut home).await?.unwrap();
    assert!(
        notes.contains("! db.lan answers on the LAN only: Blog publishes TCP port 5432 on the WireGuard address"),
        "{notes}"
    );
    assert!(!at_home.routes().contains(on_wireguard));

    update!(blog {
        compose: publishing.replace("5432:", "5433:")
    })
    .await?;
    let notes = proxies::sync(&hub(&app), &mut home).await?.unwrap();
    assert!(!notes.contains("Blog"), "{notes}");
    assert!(at_home.routes().contains(on_wireguard));

    // One that runs lets go of nothing before its deploy.
    was_deployed(&blog, publishing).await?;
    proxies::sync(&hub(&app), &mut home).await?.unwrap();
    assert!(!at_home.routes().contains(on_wireguard));

    Ok(())
}

/// Traefik on that port would answer under the name, and keep the service from ever having it.
#[laravel::test]
async fn a_port_a_name_leads_to_stays_free_on_wireguard(app: Application) -> laravel::Result<()> {
    let (mut home, at_home) = proxy_on("home", "wished", "10.213.7.2", Some("192.168.1.5")).await?;
    let mut game = route(&home, "game.lan", "tcp", 8080).await?;
    let project = create!(Project { name: "Lab" }).await?;
    let service = async |name: &str| {
        create!(Service {
            project: &project,
            server_id: Some(home.server_id),
            name,
            app_name: name.to_lowercase(),
            compose: "services:\n  web:\n    image: x\n    ports: ['8080:80']\n",
        })
        .await
    };
    let (blog, notes) = (service("Blog").await?, service("Notes").await?);
    create!(ServiceDomain {
        service_id: Some(blog.id),
        proxy: &home,
        hostname: "blog.lan",
        protocol: "http",
        scope: "lan",
        port: 8080,
        public_port: 443,
    })
    .await?;
    let refusals = async |service: &Service| proxy_ports::refusals(service, &service.stack()?).await;

    let said = proxies::sync(&hub(&app), &mut home).await?.unwrap();
    assert!(
        said.contains(
            "! game.lan answers on the LAN only: blog.lan of Blog leads to TCP port 8080 on the WireGuard address"
        ),
        "{said}"
    );
    assert!(at_home.routes().contains("address: 192.168.1.5:8080/tcp"));
    assert!(!at_home.routes().contains("address: 10.213.7.2:8080/tcp"));
    assert!(refusals(&blog).await?.is_empty());
    assert!(
        refusals(&notes).await?[0].starts_with("Port 8080 on home belongs to Blog: its name blog.lan leads there.")
    );

    // A name is never in the way of the other names of its service.
    update!(game {
        service_id: Some(blog.id),
        target_host: None::<String>,
        port: 9000,
    })
    .await?;
    proxies::sync(&hub(&app), &mut home).await?.unwrap();
    assert!(at_home.routes().contains("address: 10.213.7.2:8080/tcp"));

    Ok(())
}

#[laravel::test]
async fn a_name_of_another_home_takes_no_port_of_a_stopped_service(app: Application) -> laravel::Result<()> {
    let (mut home, at_home) = proxy_on("home", "far", "10.213.7.2", Some("192.168.1.5")).await?;
    let (mut cabin, _in_the_cabin) = proxy_on("cabin", "far", "10.213.7.4", Some("192.168.50.5")).await?;
    update!(home { dns: true }).await?;
    let project = create!(Project { name: "Lab" }).await?;
    let publishing = "services:\n  game:\n    image: x\n    ports: ['192.168.1.5:25565:25565']\n";
    let mut game = create!(Service {
        project: &project,
        server_id: Some(home.server_id),
        name: "Game",
        app_name: "game",
        compose: publishing,
    })
    .await?;
    was_deployed(&game, publishing).await?;
    create!(Deployment {
        service: &game,
        server_id: game.server_id,
        action: "stop",
        status: "succeeded",
    })
    .await?;
    let far = route(&cabin, "far.lan", "tcp", 25565).await?;
    let relay = format!("relay-{}:", far.id);

    proxies::sync(&hub(&app), &mut cabin).await?.unwrap();
    let said = proxies::sync(&hub(&app), &mut home).await?.unwrap();
    assert!(
        said.contains("! far.lan isn't passed on to home's network: Game there has port 25565"),
        "{said}"
    );
    assert!(!at_home.routes().contains(&relay));
    assert!(proxy_ports::refusals(&game, &game.stack()?).await?.is_empty());

    // Once it has let go of the port the name gets it.
    update!(game {
        compose: publishing.replace(":25565:", ":25566:")
    })
    .await?;
    proxies::sync(&hub(&app), &mut home).await?.unwrap();
    assert!(at_home.routes().contains(&relay), "{}", at_home.routes());

    Ok(())
}

#[laravel::test]
async fn a_relay_another_program_took_the_port_of_is_not_promised(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let (mut home, at_home) = proxy_on("home", "dropped", "10.213.7.2", Some("192.168.1.5")).await?;
    let (mut cabin, in_the_cabin) = proxy_on("cabin", "dropped", "10.213.7.4", Some("192.168.50.5")).await?;
    update!(cabin { dns: true }).await?;
    let play = route(&home, "play.lan", "tcp", 25565).await?;
    in_the_cabin.listens("tcp LISTEN 0 4096 0.0.0.0:25565 0.0.0.0:*");

    proxies::sync(&hub(&app), &mut home).await?.unwrap();
    proxies::sync(&hub(&app), &mut cabin).await?.unwrap();
    assert_eq!(cabin.off_wireguard.clone().unwrap_or_default().relays, [play.id]);
    let page = async || app.get("/local-dns").with_cookies_from(&session).await.assert_inertia();
    page()
        .await
        .equals("names.0.address", "10.213.7.2")
        .equals("names.0.lan.0.address", serde_json::Value::Null)
        .equals("names.0.lan.0.reason", "another program there holds port 25565");

    // The same on the WireGuard side of the proxy that serves it.
    update!(home {
        off_wireguard: Some(HeldPorts {
            domains: vec![play.id],
            ..HeldPorts::default()
        })
    })
    .await?;
    page()
        .await
        .equals("names.0.address", serde_json::Value::Null)
        .equals("names.0.taken", "port 25565 there belongs to something else");

    assert!(answered(&cabin).await?.0.is_empty());
    // Another port of the name that is its own is answered for.
    let talk = route(&home, "play.lan", "udp", 9987).await?;
    assert_eq!(answered(&cabin).await?.0, ["10.213.7.2 play.lan"]);
    talk.delete().await?;

    // Its own DNS server learns of it in the very push that finds the port taken.
    update!(home { dns: true }).await?;
    at_home.listens("tcp LISTEN 0 4096 10.213.7.2:25565 0.0.0.0:*");
    proxies::sync(&hub(&app), &mut home).await?.unwrap();
    assert!(at_home.routes().contains("192.168.1.5 play.lan"));
    assert!(
        !at_home.routes().contains("10.213.7.2 play.lan"),
        "{}",
        at_home.routes()
    );

    // Once the programs are gone the next pushes answer for it and pass it on again.
    at_home.listens("");
    in_the_cabin.listens("");
    proxies::sync(&hub(&app), &mut home).await?.unwrap();
    assert!(at_home.routes().contains("10.213.7.2 play.lan"));
    proxies::sync(&hub(&app), &mut cabin).await?.unwrap();
    page().await.equals("names.0.lan.1.address", "192.168.50.5");

    Ok(())
}

#[laravel::test]
async fn two_homes_with_the_same_addresses_are_told_apart_by_name(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let (home, _) = proxy_on("home", "twins", "10.213.7.2", Some("192.168.1.5")).await?;
    let (mut cabin, in_the_cabin) = proxy_on("cabin", "twins", "10.213.7.4", Some("192.168.1.7")).await?;
    update!(cabin { dns: true }).await?;
    route(&home, "blog.lan", "http", 443).await?;
    assert_eq!(answered(&cabin).await?.1, ["192.168.1.5 blog.lan"]);

    app.put(format!("/proxies/{}", cabin.uuid))
        .with_cookies_from(&session)
        .from("/proxies")
        .form([("lan_address", "192.168.1.7"), ("home_network", " Cabin ")])
        .await
        .assert_redirect_to("/proxies");

    assert_eq!(answered(&cabin).await?.1, ["192.168.1.7 blog.lan"]);
    assert!(in_the_cabin.routes().contains("address: 10.213.7.2:443"));
    app.get("/local-dns")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals("servers.1.home.name", "Cabin")
        .equals("servers.1.home.addresses", "192.168.1.x");

    Ok(())
}

#[laravel::test]
async fn a_lan_address_can_go_while_a_dns_server_answers(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let (mut home, _) = proxy_on("home", "cleared", "10.213.7.2", Some("192.168.1.5")).await?;
    let (mut vps, _) = proxy_on("vps", "cleared", "10.213.7.1", None).await?;
    route(&home, "blog.lan", "http", 443).await?;
    route(&vps, "wiki.lan", "http", 443).await?;
    let clear = async |proxy: &Proxy| {
        app.put(format!("/proxies/{}", proxy.uuid))
            .with_cookies_from(&session)
            .from("/proxies")
            .form([("lan_address", "")])
            .await
    };

    // One that never had an address stays as it is.
    clear(&vps).await.assert_redirect_to("/proxies");
    clear(&home).await.assert_redirect_back_with_errors(&["lan_address"]);
    update!(vps { dns: true }).await?;
    clear(&home).await.assert_redirect_to("/proxies");
    home.refresh().await?;
    assert_eq!(home.lan_address, None);
    assert_eq!(answered(&vps).await?.0, ["10.213.7.1 wiki.lan", "10.213.7.2 blog.lan"]);

    Ok(())
}

/// Whatever holds the port on the serving machine was never opened for another home.
#[laravel::test]
async fn a_raw_port_is_passed_on_once_its_proxy_has_it(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let (home, at_home) = proxy_on("home", "unopened", "10.213.7.2", Some("192.168.1.5")).await?;
    let (mut cabin, in_the_cabin) = proxy_on("cabin", "unopened", "10.213.7.4", Some("192.168.50.5")).await?;
    update!(cabin { dns: true }).await?;
    let play = route(&home, "play.lan", "tcp", 25565).await?;
    let is_passed_on = || in_the_cabin.routes().contains(&format!("relay-{}:", play.id));

    at_home.refuses_routes();
    assert!(proxies::sync_affected(&hub(&app), home.id).await?.is_err());
    assert!(!is_passed_on());
    cabin.refresh().await?;
    let detail = cabin.status_detail.clone().unwrap_or_default();
    assert!(
        detail
            .contains("! play.lan isn't passed on to cabin's network: the proxy on home hasn't opened port 25565 yet"),
        "{detail}"
    );

    at_home.takes_routes();
    app.post(format!("/proxies/{}/syncs", home.uuid))
        .with_cookies_from(&session)
        .await
        .assert_redirect();
    assert!(is_passed_on());

    // Also when it is pushed by itself, as by the minute's tick or a changed middleware.
    let mut home = home;
    home.refresh().await?;
    update!(home { off_wireguard: None }).await?;
    assert!(proxies::sync(&hub(&app), &mut cabin).await?.is_ok());
    assert!(!is_passed_on());
    assert!(proxies::sync(&hub(&app), &mut home).await?.is_ok());
    assert!(is_passed_on());
    let pushes = in_the_cabin.took().len();
    assert!(proxies::sync(&hub(&app), &mut home).await?.is_ok());
    assert_eq!(in_the_cabin.took().len(), pushes, "nothing new to tell");

    // Another port is another promise.
    let mut play = play.clone();
    update!(play { public_port: 25566 }).await?;
    at_home.refuses_routes();
    assert!(proxies::sync_affected(&hub(&app), home.id).await?.is_err());
    assert!(!is_passed_on());

    Ok(())
}
