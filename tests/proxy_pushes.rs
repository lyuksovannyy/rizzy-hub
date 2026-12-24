//! Pushes of one proxy's routes that overlap. A stand-in for `ssh` keeps what each server was
//! told last, and can be told to stall. It is found through PATH, so this file is on its own.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use app::config::hub::Hub;
use app::models::{Proxy, Server, ServiceDomain};
use app::support::{operations, proxies};
use laravel::model::{create, update};
use laravel::task;
use laravel::testing::prelude::*;

/// `<host>.routes` is the last configuration a server took. While `<host>.stall` exists, the
/// first push waits right before writing it, and says so with `<host>.stalled`.
const SSH: &str = r#"#!/bin/sh
dir=$(dirname "$0")
for command; do case "$command" in podman@*) host=${command#podman@} ;; esac; done
cat > /dev/null
case "$command" in *traefik:v*) ;; *) exit 0 ;; esac
if [ -e "$dir/$host.stall" ] && [ ! -e "$dir/$host.stalled" ]; then
    : > "$dir/$host.stalled"
    while [ -e "$dir/$host.stall" ]; do sleep 0.05; done
fi
printf '%s' "$command" > "$dir/$host.routes"
"#;

static SERVERS: LazyLock<PathBuf> = LazyLock::new(|| {
    use std::os::unix::fs::PermissionsExt;

    let dir = std::env::temp_dir().join(format!("rizzy-proxy-pushes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("ssh"), SSH).unwrap();
    std::fs::set_permissions(dir.join("ssh"), PermissionsExt::from_mode(0o755)).unwrap();
    let path = std::env::var("PATH").unwrap_or_default();
    // SAFETY: every test here comes through this before it does anything else.
    unsafe { std::env::set_var("PATH", format!("{}:{path}", dir.display())) };
    dir
});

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

async fn appears(file: &Path) {
    for _ in 0..200 {
        if file.exists() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{} never appeared", file.display());
}

#[laravel::test]
async fn a_slow_push_cannot_open_a_domain_that_was_guarded_meanwhile(app: Application) -> laravel::Result<()> {
    let servers = SERVERS.clone();
    let (proxy, mut domain) = proxy_on("slow.test").await?;
    let push = || {
        let (hub, mut proxy) = (hub(&app), proxy.clone());
        task::spawn(async move { proxies::sync(&hub, &mut proxy).await })
    };
    std::fs::write(servers.join("slow.test.stall"), "").unwrap();

    let older = push();
    appears(&servers.join("slow.test.stalled")).await;
    update!(domain { guarded: true }).await?;
    let newer = push();
    // Long enough for the newer one to get through if nothing held it back...
    tokio::time::sleep(Duration::from_secs(1)).await;
    std::fs::remove_file(servers.join("slow.test.stall")).unwrap();
    older.await??.unwrap();
    newer.await??.unwrap();

    let routes = std::fs::read_to_string(servers.join("slow.test.routes")).unwrap();
    assert!(routes.contains("servers: []"), "{routes}");
    assert!(!routes.contains("http://127.0.0.1:8080"), "{routes}");
    let proxy = Proxy::find_or_fail(proxy.id).await?;
    assert_eq!(proxy.pusher, None);
    assert_eq!(proxy.status, "running");

    Ok(())
}

#[laravel::test]
async fn a_push_waits_for_another_process_until_that_one_is_gone(app: Application) -> laravel::Result<()> {
    let servers = SERVERS.clone();
    let (mut proxy, _) = proxy_on("busy.test").await?;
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
    assert!(!servers.join("busy.test.routes").exists());

    update!(proxy {
        pusher_seen_at: Some(laravel::now().timestamp() - 3.minutes())
    })
    .await?;
    push.await??.unwrap();
    assert!(servers.join("busy.test.routes").exists());

    Ok(())
}

#[laravel::test]
async fn a_push_that_lost_its_turn_stops(app: Application) -> laravel::Result<()> {
    let servers = SERVERS.clone();
    let (mut proxy, _) = proxy_on("lost.test").await?;
    std::fs::write(servers.join("lost.test.stall"), "").unwrap();
    let push = {
        let (hub, mut proxy) = (hub(&app), proxy.clone());
        task::spawn(async move { proxies::sync(&hub, &mut proxy).await })
    };
    appears(&servers.join("lost.test.stalled")).await;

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
    let _ = std::fs::remove_file(servers.join("lost.test.stall"));

    Ok(())
}
