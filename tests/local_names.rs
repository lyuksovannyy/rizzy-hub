//! Where `.lan`, `.home` and `.internal` names lead and what serves them, against a stand-in for
//! `ssh`.

use app::config::hub::Hub;
use app::models::{Proxy, Server, ServiceDomain};
use app::support::proxies;
use laravel::model::create;
use laravel::testing::prelude::*;

mod fake_ssh;

use fake_ssh::FakeServer;

fn hub(app: &Application) -> Hub {
    app.config().section::<Hub>().clone()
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
