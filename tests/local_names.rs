//! Where `.lan`, `.home` and `.internal` names lead and what serves them, against a stand-in for
//! `ssh`.

use app::config::hub::Hub;
use app::models::{HeldPorts, Proxy, Server, ServiceDomain, User};
use app::support::proxies;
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
        off_wireguard: Some(HeldPorts { domains: vec![play.id] })
    })
    .await?;
    proxies::sync(&hub(&app), &mut cabin).await?.unwrap();
    assert!(!in_the_cabin.routes().contains(&relay(&play)));
    assert!(in_the_cabin.routes().contains(&relay(&films)));
    // The next push finds out anew.
    proxies::sync(&hub(&app), &mut home).await?.unwrap();
    assert_eq!(home.off_wireguard, Some(HeldPorts::default()));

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
