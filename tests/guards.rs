//! What the proxies were really told about guarded domains, and what may run at the address they
//! ask. A stand-in for `ssh` plays the servers, another one Authentik.

use std::sync::Arc;

use app::config::hub::Hub;
use app::models::{
    AuthentikSetup, Database, Deployment, Project, Proxy, Server, Service, ServiceDomain, SetupState, User,
};
use app::support::deploys::{self, Action};
use app::support::{authentik_setup, guards, proxies};
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use serde_json::json;

mod fake_authentik;
mod fake_ssh;

use fake_authentik::{FakeAuthentik, OUTPOST, fake};
use fake_ssh::FakeServer;

const AUTHENTIK: &str = "services:\n  server:\n    image: ghcr.io/goauthentik/server:2026.11.0\n    command: server\n    ports: ['9000:9000']\n  worker:\n    image: ghcr.io/goauthentik/server:2026.11.0\n    command: worker\n";

/// An Authentik on `home` that guards a domain on the proxies of `gateway` and `second`.
struct Lab {
    hub: Hub,
    itself: Arc<FakeAuthentik>,
    project: Project,
    authentik: Service,
    home: (Server, FakeServer),
    gateway: (Proxy, FakeServer),
    second: (Proxy, FakeServer),
}

async fn server(name: &str, test: &str, wg_address: &str) -> laravel::Result<(Server, FakeServer)> {
    let fake = FakeServer::new(&format!("{name}-{test}.test"));
    let server = create!(Server {
        name,
        host: &fake.host,
        port: 22,
        username: "podman",
        public_key: "",
        wg_address: Some(wg_address),
    })
    .await?;

    Ok((server, fake))
}

/// `test` keeps the servers of tests that run at the same time apart.
async fn lab(app: &Application, test: &str) -> laravel::Result<Lab> {
    let itself = fake(app);
    let home = server("home", test, "10.213.7.2").await?;
    let project = create!(Project { name: "Installed apps" }).await?;
    let authentik = create!(Service {
        project: &project,
        server_id: Some(home.0.id),
        name: "Authentik",
        app_name: "authentik-abc123",
        compose: AUTHENTIK,
        env: Some("ROOT_URL=https://auth.example.com/\n"),
        status: "running",
    })
    .await?;
    let mut setup = AuthentikSetup::of(&authentik).await?;
    update!(setup {
        state: SetupState::Ready,
        admin_uuid: Some("0c9d6f3e-admin"),
        failure: None,
    })
    .await?;

    let guarded_on = async |name: &str, wg_address: &str| -> laravel::Result<(Proxy, FakeServer)> {
        let (server, fake) = server(name, test, wg_address).await?;
        let proxy = create!(Proxy { server: &server }).await?;
        create!(ServiceDomain {
            proxy: &proxy,
            hostname: format!("{name}.example.com"),
            protocol: "http",
            scope: "public",
            port: 8080,
            public_port: 443,
            target_host: Some("127.0.0.1"),
            guarded: true,
            authentik_id: Some(authentik.id),
        })
        .await?;
        Ok((proxy, fake))
    };
    let gateway = guarded_on("gateway", "10.213.7.1").await?;
    let second = guarded_on("second", "10.213.7.3").await?;
    app.tick("reopen-guards").await?;
    assert!(asks(&gateway.1) && asks(&second.1), "both proxies are told at once");

    Ok(Lab {
        hub: app.config().section::<Hub>().clone(),
        itself,
        project,
        authentik,
        home,
        gateway,
        second,
    })
}

impl Lab {
    /// What the hub finds when it looks for Authentik's web server.
    fn authentik_is(&self, there: bool) {
        *self.itself.outpost.lock().unwrap() = Ok(there.then_some(OUTPOST));
    }

    async fn other(&self, compose: &str) -> laravel::Result<Service> {
        create!(Service {
            project: &self.project,
            server_id: Some(self.home.0.id),
            name: "Other",
            app_name: "other-abc123",
            compose,
        })
        .await
    }

    /// Runs one operation to its end and answers with its status and log.
    async fn run(&self, service: &Service, action: Action) -> laravel::Result<(String, String)> {
        let mut deployment = create!(Deployment {
            service: service,
            action: if action == Action::Stop { "stop" } else { "deploy" },
            status: "queued",
        })
        .await?;
        deploys::running(deployment.id, action, self.hub.clone()).await?;
        deployment.refresh().await?;

        Ok((deployment.status, deployment.log.unwrap_or_default()))
    }

    async fn push(&self, proxy: &Proxy) -> laravel::Result<Result<String, String>> {
        proxies::sync(&self.hub, &mut proxy.clone()).await
    }
}

/// Whether the proxy on this server asks Authentik; closed otherwise.
fn asks(server: &FakeServer) -> bool {
    let routes = server.routes();
    let asks = routes.contains(&format!("http://{OUTPOST}/outpost.goauthentik.io/auth/traefik"));
    assert_ne!(asks, routes.contains("servers: []"), "{}: {routes}", server.host);
    asks
}

fn nginx(port: &str) -> String {
    format!("services:\n  web:\n    image: docker.io/library/nginx:1.27\n    ports: ['{port}']\n")
}

#[laravel::test]
async fn a_database_variable_does_not_hide_what_a_deploy_puts_there(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "variable").await?;
    let (gateway, home) = (&lab.gateway.1, &lab.home.1);
    create!(Database {
        project: &lab.project,
        server_id: Some(lab.home.0.id),
        service_id: None,
        name: "main",
        engine: "mariadb",
        version: Some("11.8".to_owned()),
        container: "main-db-abc123",
        port: 9000,
        database_name: Some("main".to_owned()),
        username: Some("main".to_owned()),
        password: Some("0123456789abcdef0123".to_owned()),
        root_password: Some("fedcba98765432100123".to_owned()),
        log: None,
        runner: None,
    })
    .await?;
    let needs_it = "    environment: {DB: '${DB_MAIN_PASSWORD:?no database}'}\n";

    let other = lab.other(&(nginx("9000:80") + needs_it)).await?;
    let (status, log) = lab.run(&other, Action::Deploy).await?;
    assert_eq!(status, "failed", "{log}");
    assert!(log.contains("where the proxies ask Authentik"), "{log}");
    assert!(!home.commands().contains("nginx"), "{}", home.commands());

    let web_server = "    image: ghcr.io/goauthentik/server:2026.11.0\n    command: server\n    ports: ['9000:9000']\n";
    let replaced = AUTHENTIK.replacen(
        web_server,
        &format!("    image: docker.io/library/nginx:1.27\n    ports: ['9000:80']\n{needs_it}"),
        1,
    );
    let mut authentik = lab.authentik.clone();
    update!(authentik { compose: replaced }).await?;
    lab.authentik_is(false);
    gateway.goes_down();
    let (status, log) = lab.run(&authentik, Action::Deploy).await?;
    assert_eq!(status, "failed", "{log}");
    assert!(log.contains("couldn't be told to stop that first"), "{log}");
    assert!(!home.commands().contains("nginx"), "{}", home.commands());

    gateway.comes_back();
    let (status, log) = lab.run(&authentik, Action::Deploy).await?;
    assert_eq!(status, "succeeded", "{log}");
    assert!(home.commands().contains("'10.213.7.2:9000:80'"), "{}", home.commands());
    assert!(!asks(gateway) && !asks(&lab.second.1));

    Ok(())
}

#[laravel::test]
async fn every_proxy_gets_its_domains_back(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "back").await?;
    let (gateway, second) = (&lab.gateway, &lab.second);
    lab.authentik_is(false);
    app.tick("reopen-guards").await?;
    assert!(
        !asks(&gateway.1) && !asks(&second.1),
        "a proxy may not ask whoever is there now"
    );

    // Seen again right when one proxy can't be told, and by a push of the other one.
    lab.authentik_is(true);
    gateway.1.goes_down();
    lab.push(&second.0).await?.unwrap();
    app.tick("reopen-guards").await?;
    assert!(asks(&second.1) && !asks(&gateway.1));

    gateway.1.comes_back();
    app.tick("reopen-guards").await?;
    assert!(asks(&gateway.1), "nobody has to do anything for it");

    // A minute without an answer closes nothing.
    *lab.itself.outpost.lock().unwrap() = Err("no route to host".into());
    app.tick("reopen-guards").await?;
    assert!(asks(&gateway.1) && asks(&second.1));

    // Nor does it while another proxy is behind, whose push looks as well.
    lab.authentik_is(false);
    gateway.1.goes_down();
    app.tick("reopen-guards").await?;
    lab.authentik_is(true);
    app.tick("reopen-guards").await?;
    assert!(asks(&second.1));
    *lab.itself.outpost.lock().unwrap() = Err("no route to host".into());
    for _ in 0..2 {
        app.tick("reopen-guards").await?;
        assert!(asks(&second.1));
    }

    Ok(())
}

#[laravel::test]
async fn an_address_stays_authentiks_until_every_proxy_let_go(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "kept").await?;
    let (gateway, second) = (&lab.gateway, &lab.second);
    let other = lab.other(&nginx("9000:80")).await?;
    lab.authentik_is(false);
    gateway.1.goes_down();
    lab.push(&gateway.0).await?.unwrap_err();
    app.tick("reopen-guards").await?;
    assert!(!asks(&second.1));
    assert!(asks(&gateway.1), "it wasn't told yet");

    let (status, log) = lab.run(&other, Action::Deploy).await?;
    assert_eq!(status, "failed", "{log}");
    assert!(
        log.contains("The proxy on gateway may still ask Authentik on port 9000"),
        "{log}"
    );
    assert!(!lab.home.1.commands().contains("nginx"));

    gateway.1.comes_back();
    app.tick("reopen-guards").await?;
    assert!(!asks(&gateway.1), "it is told as soon as it answers");
    let (status, log) = lab.run(&other, Action::Deploy).await?;
    assert_eq!(status, "succeeded", "{log}");

    Ok(())
}

#[laravel::test]
async fn a_proxy_that_is_closed_already_does_not_keep_authentik_down(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "return").await?;
    let gateway = &lab.gateway;
    lab.authentik_is(false);
    app.tick("reopen-guards").await?;
    assert!(!asks(&gateway.1));
    gateway.1.goes_down();

    let (status, log) = lab.run(&lab.authentik, Action::Deploy).await?;
    assert_eq!(status, "succeeded", "{log}");

    // It may still ask, but the web server returns to exactly there.
    gateway.1.comes_back();
    lab.authentik_is(true);
    app.tick("reopen-guards").await?;
    gateway.1.goes_down();
    lab.authentik_is(false);
    app.tick("reopen-guards").await?;
    assert!(asks(&gateway.1));
    let (status, log) = lab.run(&lab.authentik, Action::Deploy).await?;
    assert_eq!(status, "succeeded", "{log}");
    let (status, log) = lab.run(&lab.authentik, Action::Stop).await?;
    assert_eq!(status, "failed", "{log}");

    Ok(())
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

fn container(name: &str, stack: &str, image: &str, command: &str, port: &str) -> serde_json::Value {
    json!({
        "Id": format!("id-of-{name}"),
        "Name": name,
        "State": { "Status": "exited", "Running": false },
        "Config": {
            "Image": image,
            "Cmd": [command],
            "Entrypoint": ["dumb-init", "--", "ak"],
            "Labels": { "rizzy.stack": stack },
        },
        "HostConfig": { "PortBindings": { port: [{ "HostIp": "10.213.7.2", "HostPort": "9000" }] } },
    })
}

#[laravel::test]
async fn containers_changed_by_hand_follow_the_same_rules(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "by-hand").await?;
    let session = unlocked(&app).await?;
    let (gateway, home) = (&lab.gateway.1, &lab.home.1);
    let act = async |name: &str, action: &str| {
        app.post(format!("/containers/{}/{name}/actions", lab.home.0.uuid))
            .with_cookies_from(&session)
            .from("/containers")
            .form([("action", action)])
            .await
            .assert_redirect_to("/containers");
        home.commands().contains(&format!("'id-of-{name}'"))
            && home.commands().contains(&format!("'podman' '{action}'"))
    };

    // From before Authentik was installed. A restart starts it as well.
    let web = "other-abc123-web";
    home.has_container(&container(
        web,
        "other-abc123",
        "docker.io/library/nginx:1.27",
        "nginx",
        "80/tcp",
    ));
    for action in ["start", "restart"] {
        act(web, action).await;
        assert!(
            !home.commands().contains(&format!("'podman' '{action}'")),
            "{}",
            home.commands()
        );
    }
    assert!(asks(gateway));

    let web_server = "authentik-abc123-server";
    let image = "ghcr.io/goauthentik/server:2026.11.0";
    home.has_container(&container(web_server, "authentik-abc123", image, "server", "9000/tcp"));
    gateway.goes_down();
    act(web_server, "stop").await;
    assert!(!home.commands().contains("'podman' 'stop'"), "a proxy can't be told");
    gateway.comes_back();

    // It is still seen running while the proxies are told.
    assert!(act(web_server, "stop").await, "{}", home.commands());
    assert!(!asks(gateway) && !asks(&lab.second.1));
    lab.authentik_is(false);
    app.tick("reopen-guards").await?;

    assert!(act(web_server, "start").await, "its own place: {}", home.commands());
    lab.authentik_is(true);
    app.tick("reopen-guards").await?;
    assert!(asks(gateway) && asks(&lab.second.1));

    Ok(())
}

#[laravel::test]
async fn the_hosts_page_shows_what_the_proxy_took(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "shown").await?;
    let session = unlocked(&app).await?;
    let shown = async |first: &str, second: &str| {
        app.get("/hosts")
            .with_cookies_from(&session)
            .await
            .assert_inertia()
            .equals("hosts.0.hostname", "gateway.example.com")
            .equals("hosts.0.guard", first)
            .equals("hosts.1.guard", second);
    };
    shown("guarded", "guarded").await;

    lab.authentik_is(false);
    lab.gateway.1.goes_down();
    app.tick("reopen-guards").await?;
    shown("pending", "closed").await;

    // Authentik is seen by a push of the second proxy only.
    lab.gateway.1.comes_back();
    app.tick("reopen-guards").await?;
    lab.authentik_is(true);
    lab.push(&lab.second.0).await?.unwrap();
    shown("closed", "guarded").await;

    Ok(())
}

#[laravel::test]
async fn a_raw_route_does_not_get_the_address_either(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "raw").await?;
    let session = unlocked(&app).await?;
    let proxy = create!(Proxy {
        server: &lab.home.0,
        lan_address: Some("192.168.1.5"),
    })
    .await?;
    let route = async |hostname: &str, public_port: &str| {
        app.post(format!("/proxies/{}/routes", proxy.uuid))
            .with_cookies_from(&session)
            .from("/proxies")
            .form([
                ("hostname", hostname),
                ("protocol", "tcp"),
                ("target", "127.0.0.1:8081"),
                ("public_port", public_port),
            ])
            .await
    };

    // Seen there, and later only kept for a proxy that wasn't told.
    route("raw.example.com", "9000")
        .await
        .assert_redirect_back_with_errors(&["public_port"]);
    lab.authentik_is(false);
    lab.gateway.1.goes_down();
    app.tick("reopen-guards").await?;
    assert!(asks(&lab.gateway.1));
    for hostname in ["raw.example.com", "raw.internal"] {
        route(hostname, "9000")
            .await
            .assert_redirect_back_with_errors(&["public_port"]);
    }
    route("raw.lan", "9000").await.assert_redirect_to("/proxies");
    route("raw.example.com", "9001").await.assert_redirect_to("/proxies");
    app.assert_database_count("service_domains", 4).await;

    // One from before Authentik was there isn't served either, and doesn't hold up the others.
    create!(ServiceDomain {
        proxy: &proxy,
        hostname: "old.example.com",
        protocol: "tcp",
        scope: "public",
        port: 8082,
        public_port: 9000,
        target_host: Some("127.0.0.1"),
    })
    .await?;
    let notes = lab.push(&proxy).await?.unwrap();
    assert!(notes.contains("! old.example.com isn't served"), "{notes}");
    assert!(notes.contains("may still ask Authentik on port 9000"), "{notes}");
    let served = lab.home.1.routes();
    assert!(
        served.contains("tcp-9001") && !served.contains("127.0.0.1:8082"),
        "{served}"
    );

    lab.gateway.1.comes_back();
    app.tick("reopen-guards").await?;
    lab.push(&proxy).await?.unwrap();
    assert!(lab.home.1.routes().contains("127.0.0.1:8082"));

    Ok(())
}

#[laravel::test]
async fn a_proxy_that_is_gone_for_good_can_be_forgotten(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "gone").await?;
    let session = unlocked(&app).await?;
    let (proxy, server) = &lab.gateway;
    let delete = async |path: &str| {
        app.delete(format!("/{path}/{}", proxy.uuid))
            .with_cookies_from(&session)
            .from("/proxies")
            .await
            .assert_redirect_to("/proxies");
        Proxy::find(proxy.id).await
    };

    server.goes_down();
    assert!(delete("lost-proxies").await?.is_some(), "it still has a domain");
    let domain = ServiceDomain::query()
        .filter(ServiceDomain::proxy_id.eq(proxy.id))
        .first_or_fail()
        .await?;
    app.delete(format!("/service-domains/{}", domain.uuid))
        .with_cookies_from(&session)
        .await
        .assert_redirect();
    let (status, log) = lab.run(&lab.authentik, Action::Stop).await?;
    assert_eq!(status, "failed", "{log}");
    assert!(log.contains("The proxy on gateway may ask Authentik"), "{log}");
    assert!(log.contains("choose Forget"), "{log}");

    let kept = delete("proxies").await?.expect("Traefik there can't be stopped");
    assert_eq!(kept.status, "failed");
    server.comes_back();
    assert!(delete("lost-proxies").await?.is_some(), "it answers");
    server.goes_down();
    assert!(delete("lost-proxies").await?.is_none());

    let (status, log) = lab.run(&lab.authentik, Action::Stop).await?;
    assert_eq!(status, "succeeded", "{log}");

    Ok(())
}

#[laravel::test]
async fn authentik_returns_to_its_place_whatever_an_older_hub_told(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "older").await?;
    let mut gateway = Proxy::find_or_fail(lab.gateway.0.id).await?;
    update!(gateway { guards: None }).await?;
    lab.gateway.1.goes_down();
    lab.authentik_is(false);
    app.tick("reopen-guards").await?;

    let (status, log) = lab.run(&lab.authentik, Action::Deploy).await?;
    assert_eq!(status, "failed", "nobody knows where it was: {log}");
    lab.home.1.has_container(&container(
        "authentik-abc123-server",
        "authentik-abc123",
        "ghcr.io/goauthentik/server:2026.11.0",
        "server",
        "9000/tcp",
    ));
    let mut moved = lab.authentik.clone();
    update!(moved {
        compose: AUTHENTIK.replace("9000:9000", "9001:9000")
    })
    .await?;
    let (status, log) = lab.run(&moved, Action::Deploy).await?;
    assert_eq!(status, "failed", "{log}");
    assert!(log.contains("couldn't be told to stop that first"), "{log}");
    update!(moved { compose: AUTHENTIK }).await?;
    let (_, log) = lab.run(&moved, Action::Deploy).await?;
    assert!(!log.contains("couldn't be told"), "{log}");
    assert!(lab.home.1.commands().contains("'10.213.7.2:9000:9000'"), "{log}");

    Ok(())
}

/// Guards the domain with `authentik` the way the page does.
async fn guard(app: &Application, session: &TestResponse, domain: &ServiceDomain, authentik: &Service) {
    app.put(format!("/service-domains/{}", domain.uuid))
        .with_cookies_from(session)
        .from("/hosts")
        .form([
            ("target", format!("127.0.0.1:{}", domain.port)),
            ("authentik", authentik.uuid.to_string()),
        ])
        .await
        .assert_redirect_to("/hosts");
}

/// What the hosts page says about the domain's sign-in.
async fn shown(app: &Application, session: &TestResponse, domain: &ServiceDomain) -> String {
    let page = app.get("/hosts").with_cookies_from(session).await;
    let hosts = page.assert_inertia().page().props["hosts"].clone();
    let hosts = hosts.as_array().expect("hosts");
    let host = hosts
        .iter()
        .find(|host| host["uuid"] == json!(domain.uuid))
        .expect("the domain");

    host["guard"].as_str().expect("a word").to_owned()
}

async fn until_shown(app: &Application, session: &TestResponse, domain: &ServiceDomain, wanted: &str) {
    for _ in 0..100 {
        if shown(app, session, domain).await == wanted {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("{} never became {wanted}", domain.hostname);
}

async fn open_domain(proxy: &Proxy, hostname: &str) -> laravel::Result<ServiceDomain> {
    create!(ServiceDomain {
        proxy: proxy,
        hostname,
        protocol: "http",
        scope: "public",
        port: 8081,
        public_port: 443,
        target_host: Some("127.0.0.1"),
    })
    .await
}

/// How the server's proxy treats one of its domains, by the services and middlewares it was told.
fn told(server: &FakeServer, domain: &ServiceDomain) -> &'static str {
    let routes = server.routes();
    let name = format!("domain-{}", domain.id);
    if !routes.contains(&domain.hostname) {
        "nothing"
    } else if routes.contains(&format!("{name}-sign-in")) {
        "asks"
    } else if routes.contains("http://127.0.0.1:8081") {
        "open"
    } else {
        "closed"
    }
}

#[laravel::test]
async fn a_new_guard_waits_for_its_outpost_to_know_the_domain(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "new").await?;
    let session = unlocked(&app).await?;
    let (gateway, server) = &lab.gateway;
    let domain = open_domain(gateway, "new.example.com").await?;
    lab.push(gateway).await?.unwrap();
    assert_eq!(told(server, &domain), "open");

    *lab.itself.unheard.lock().unwrap() = vec![domain.hostname.clone()];
    guard(&app, &session, &domain, &lab.authentik).await;
    assert_eq!(shown(&app, &session, &domain).await, "setup");
    lab.push(gateway).await?.unwrap();
    app.tick("reopen-guards").await?;
    assert_eq!(told(server, &domain), "open", "visitors would meet a 404");
    assert!(asks(server), "the other domain is guarded all the while");

    lab.itself.unheard.lock().unwrap().clear();
    until_shown(&app, &session, &domain, "guarded").await;
    assert_eq!(told(server, &domain), "asks");

    Ok(())
}

#[laravel::test]
async fn a_guard_is_set_up_when_nobody_noted_where_authentik_is(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "unnoted").await?;
    let mut setup = AuthentikSetup::of(&lab.authentik).await?;
    update!(setup { outpost: None }).await?;
    let mut domain = open_domain(&lab.gateway.0, "unnoted.example.com").await?;
    update!(domain {
        authentik_id: Some(lab.authentik.id),
        guarded: true,
    })
    .await?;
    let ready = authentik_setup::ready(&lab.authentik).await?.expect("ready");

    let set_up = guards::set_up(&lab.hub, &domain, &ready);
    let done = tokio::time::timeout(std::time::Duration::from_secs(20), set_up).await;
    assert!(done.expect("it doesn't wait for somebody else to look")?);
    assert_eq!(told(&lab.gateway.1, &domain), "asks");

    Ok(())
}

#[laravel::test]
async fn a_guard_that_never_comes_up_closes_the_domain(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "never").await?;
    let session = unlocked(&app).await?;
    let (gateway, server) = &lab.gateway;
    let domain = open_domain(gateway, "never.example.com").await?;
    *lab.itself.unheard.lock().unwrap() = vec![domain.hostname.clone()];
    guard(&app, &session, &domain, &lab.authentik).await;
    lab.push(gateway).await?.unwrap();
    assert_eq!(told(server, &domain), "open");

    app.travel(4.minutes());
    app.tick("reopen-guards").await?;
    assert_eq!(told(server, &domain), "closed");
    assert_eq!(shown(&app, &session, &domain).await, "closed");

    // Asked for once more, it stays closed until the guard is there.
    let mut domain = ServiceDomain::find_or_fail(domain.id).await?;
    update!(domain { authentik_id: None }).await?;
    guard(&app, &session, &domain, &lab.authentik).await;
    lab.push(gateway).await?.unwrap();
    assert_eq!(told(server, &domain), "closed", "it never opens again by itself");
    lab.itself.unheard.lock().unwrap().clear();
    app.tick("reopen-guards").await?;
    assert_eq!(told(server, &domain), "asks");

    Ok(())
}
