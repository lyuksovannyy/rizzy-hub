//! Pushes of one proxy's routes that overlap, against a stand-in for `ssh` that can stall.

use std::time::Duration;

use app::config::hub::Hub;
use app::models::{Proxy, Server, ServiceDomain};
use app::support::{operations, proxies};
use laravel::model::{create, update};
use laravel::task;
use laravel::testing::prelude::*;

mod fake_ssh;

use fake_ssh::FakeServer;

fn hub(app: &Application) -> Hub {
    app.config().section::<Hub>().clone()
}

/// A proxy serving one open domain.
async fn proxy_on(host: &str) -> laravel::Result<(Proxy, ServiceDomain)> {
    let server = create!(Server {
        name: host,
        host,
        port: 22,
        username: "podman",
        public_key: "",
    })
    .await?;
    let proxy = create!(Proxy { server: &server }).await?;
    let domain = create!(ServiceDomain {
        proxy: &proxy,
        hostname: "web.example.com",
        protocol: "http",
        scope: "public",
        port: 8080,
        public_port: 443,
        target_host: Some("127.0.0.1"),
    })
    .await?;

    Ok((proxy, domain))
}

#[laravel::test]
async fn a_slow_push_cannot_open_a_domain_that_was_guarded_meanwhile(app: Application) -> laravel::Result<()> {
    let server = FakeServer::new("slow.test");
    let (proxy, mut domain) = proxy_on(&server.host).await?;
    let push = || {
        let (hub, mut proxy) = (hub(&app), proxy.clone());
        task::spawn(async move { proxies::sync(&hub, &mut proxy).await })
    };
    server.stall();

    let older = push();
    server.stalled().await;
    update!(domain { guarded: true }).await?;
    let newer = push();
    // Long enough for the newer one to get through if nothing held it back...
    tokio::time::sleep(Duration::from_secs(1)).await;
    server.go_on();
    older.await??.unwrap();
    newer.await??.unwrap();

    let routes = server.routes();
    assert!(routes.contains("servers: []"), "{routes}");
    assert!(!routes.contains("http://127.0.0.1:8080"), "{routes}");
    let proxy = Proxy::find_or_fail(proxy.id).await?;
    assert_eq!(proxy.pusher, None);
    assert_eq!(proxy.status, "running");

    Ok(())
}

#[laravel::test]
async fn a_push_waits_for_another_process_until_that_one_is_gone(app: Application) -> laravel::Result<()> {
    let server = FakeServer::new("busy.test");
    let (mut proxy, _) = proxy_on(&server.host).await?;
    update!(proxy {
        pusher: Some("cli-scheduler/1"),
        pusher_seen_at: Some(laravel::now()),
    })
    .await?;

    let push = {
        let (hub, mut proxy) = (hub(&app), proxy.clone());
        task::spawn(async move { proxies::sync(&hub, &mut proxy).await })
    };
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(!push.is_finished());
    assert!(server.routes().is_empty());

    update!(proxy {
        pusher_seen_at: Some(laravel::now().timestamp() - 3.minutes())
    })
    .await?;
    push.await??.unwrap();
    assert!(!server.routes().is_empty());

    Ok(())
}

#[laravel::test]
async fn a_push_that_lost_its_turn_stops(app: Application) -> laravel::Result<()> {
    let server = FakeServer::new("lost.test");
    let (mut proxy, _) = proxy_on(&server.host).await?;
    server.stall();
    let push = {
        let (hub, mut proxy) = (hub(&app), proxy.clone());
        task::spawn(async move { proxies::sync(&hub, &mut proxy).await })
    };
    server.stalled().await;

    update!(proxy {
        pusher: Some("cli-scheduler/1")
    })
    .await?;
    let outcome = tokio::time::timeout(operations::BEAT * 2, push)
        .await
        .expect("it stops")??;

    assert!(outcome.unwrap_err().contains("took over"));
    proxy.refresh().await?;
    assert_eq!(proxy.pusher.as_deref(), Some("cli-scheduler/1"), "not its turn to end");
    server.go_on();

    Ok(())
}
