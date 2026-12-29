//! Outposts of the hub's Authentik on other servers: who may get one, what each proxy is told to
//! ask, and what happens when one stops answering or goes away. A stand-in for `ssh` plays the
//! servers, another one Authentik.

use std::sync::Arc;

use app::config::hub::Hub;
use app::models::{
    AppInstall, AuthentikSetup, Deployment, InstallRole, Notification, Outpost, OutpostState, Project, Proxy, Server,
    Service, ServiceDomain, SetupState, SsoWiring, User, WiringState,
};
use app::support::deploys::{self, Action};
use app::support::sso_wiring::{self, Connection, State};
use app::support::{guards, proxies};
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

mod fake_authentik;
mod fake_ssh;

use fake_authentik::{FakeAuthentik, OUTPOST, fake};
use fake_ssh::FakeServer;

const AUTHENTIK: &str = "services:\n  server:\n    image: ghcr.io/goauthentik/server:2026.11.0\n    command: server\n    ports: ['9000:9000']\n  worker:\n    image: ghcr.io/goauthentik/server:2026.11.0\n    command: worker\n";

/// An Authentik on `home`, and `nas` whose proxy serves `photos.example.com` behind its sign-in.
struct Lab {
    hub: Hub,
    session: TestResponse,
    itself: Arc<FakeAuthentik>,
    authentik: Service,
    home: (Server, FakeServer),
    nas: (Server, FakeServer),
    proxy: Proxy,
    photos: ServiceDomain,
}

async fn server(name: &str, test: &str, wg_address: Option<&str>) -> laravel::Result<(Server, FakeServer)> {
    let fake = FakeServer::new(&format!("{name}-{test}.test"));
    let server = create!(Server {
        name,
        host: &fake.host,
        port: 22,
        username: "podman",
        public_key: "",
        status: "ready",
        wg_address,
    })
    .await?;

    Ok((server, fake))
}

/// `test` keeps the servers of tests that run at the same time apart.
async fn lab(app: &Application, test: &str) -> laravel::Result<Lab> {
    let itself = fake(app);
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
    let session = app
        .post("/unlock")
        .with_cookies_from(&login)
        .form([("password", "correct-horse")])
        .await;

    let home = server("home", test, Some("10.213.7.2")).await?;
    let nas = server("nas", test, Some("10.213.7.3")).await?;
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
    create!(AppInstall {
        service: &authentik,
        app_key: "authentik",
        role: InstallRole::Core,
        singleton_key: Some("authentik"),
    })
    .await?;
    let mut setup = AuthentikSetup::of(&authentik).await?;
    update!(setup {
        state: SetupState::Ready,
        admin_uuid: Some("0c9d6f3e-admin"),
        failure: None,
    })
    .await?;
    let proxy = create!(Proxy { server: &nas.0 }).await?;
    let mut photos = guarded(&proxy, "photos.example.com", &authentik).await?;
    app.tick("reopen-guards").await?;
    let hub = app.config().section::<Hub>().clone();
    guards::verify(&hub, &authentik).await?;
    photos.refresh().await?;

    Ok(Lab {
        hub,
        session,
        itself,
        authentik,
        home,
        nas,
        proxy,
        photos,
    })
}

async fn guarded(proxy: &Proxy, hostname: &str, authentik: &Service) -> laravel::Result<ServiceDomain> {
    create!(ServiceDomain {
        proxy: proxy,
        hostname,
        protocol: "http",
        scope: "public",
        port: 8080,
        public_port: 443,
        target_host: Some("127.0.0.1"),
        guarded: true,
        authentik_id: Some(authentik.id),
        guard_slug: Some(app::support::authentik::guard_slug(hostname)),
    })
    .await
}

impl Lab {
    async fn add(&self, app: &Application, servers: &[&str]) -> TestResponse {
        app.post(format!("/sso/{}/outposts", self.authentik.uuid))
            .with_cookies_from(&self.session)
            .from("/sso")
            .form(servers.iter().map(|server| ("servers[]", *server)).collect::<Vec<_>>())
            .await
    }

    /// Adds one to `nas` and waits until it guards what is there.
    async fn with_outpost(&self, app: &Application) -> laravel::Result<(Outpost, Service)> {
        self.add(app, &[&self.nas.0.uuid.to_string()])
            .await
            .assert_redirect_to("/sso");
        self.settled().await?;
        let outpost = Outpost::query().first_or_fail().await?;
        let service = Service::find_or_fail(outpost.service_id).await?;
        self.until_asked(&outpost_at(&self.nas.0)).await;

        Ok((outpost, service))
    }

    /// Waits for the operations that run in the background.
    async fn settled(&self) -> laravel::Result<()> {
        for _ in 0..200 {
            let mut busy = false;
            for deployment in Deployment::query().get().await? {
                busy |= deployment.is_active();
            }
            if !busy {
                return Ok(());
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("an operation never ended");
    }

    /// Waits until the proxy on `nas` asks there, and until the hub is done telling it: a proxy
    /// that is being pushed is left alone by the minute's look.
    async fn until_asked(&self, address: &str) {
        for _ in 0..200 {
            let proxy = Proxy::find_or_fail(self.proxy.id).await.unwrap();
            if asked(&self.nas.1) == [address] && proxy.pusher.is_none() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("the proxy asks {:?}, not {address}", asked(&self.nas.1));
    }

    async fn run(&self, service: &Service, action: Action, name: &str) -> laravel::Result<(String, String)> {
        let mut deployment = create!(Deployment {
            service: service,
            action: name,
            status: "queued",
        })
        .await?;
        deploys::running(deployment.id, action, self.hub.clone()).await?;
        // Gone with its service after a removal.
        Ok(match Deployment::find(deployment.id).await? {
            Some(ended) => {
                deployment = ended;
                (deployment.status, deployment.log.unwrap_or_default())
            }
            None => ("removed".into(), String::new()),
        })
    }

    /// The only outpost as the SSO page lists it.
    async fn listed(&self, app: &Application) -> serde_json::Value {
        let page = app.get("/sso").with_cookies_from(&self.session).await;
        page.assert_inertia().page().props["outposts"]["rows"][0].clone()
    }

    async fn remove(&self, app: &Application, outpost: &Outpost) -> laravel::Result<()> {
        app.delete(format!("/outposts/{}", outpost.uuid))
            .with_cookies_from(&self.session)
            .from("/sso")
            .await
            .assert_redirect_to("/sso");
        self.settled().await
    }

    /// Whether Authentik is told to delete the outpost, at the latest by the look every minute: the
    /// tests of this process take turns at it.
    async fn forgot(&self, app: &Application, outpost: &Outpost) -> laravel::Result<bool> {
        for _ in 0..40 {
            let scripts = self.itself.scripts();
            if scripts
                .iter()
                .any(|script| script.contains("outpost.delete()") && script.contains(&outpost.uuid.to_string()))
            {
                return Ok(true);
            }
            app.tick("reopen-guards").await?;
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        Ok(false)
    }

    async fn state(&self) -> laravel::Result<OutpostState> {
        Ok(Outpost::query().first_or_fail().await?.state)
    }
}

async fn alerts() -> laravel::Result<Vec<String>> {
    Notification::query()
        .order_by(Notification::id.asc())
        .pluck(Notification::title)
        .await
}

/// What the SSO page says about a guarded domain.
async fn connection(domain: &ServiceDomain) -> laravel::Result<Connection> {
    let target = format!("guard:{}", domain.uuid);
    let lines = sso_wiring::connections().await?;
    Ok(lines.into_iter().find(|line| line.target == target).expect("a line"))
}

fn outpost_at(server: &Server) -> String {
    format!("{}:9000", server.wireguard_ip().expect("an address"))
}

/// Where the proxy on this server asks for the sign-in, each place once.
fn asked(server: &FakeServer) -> Vec<String> {
    let mut places: Vec<String> = server
        .routes()
        .split("http://")
        .filter_map(|rest| rest.split_once("/outpost.goauthentik.io/auth/traefik"))
        .map(|(address, _)| address.to_owned())
        .filter(|address| address.len() < 30)
        .collect();
    places.sort();
    places.dedup();
    places
}

fn is_closed(server: &FakeServer) -> bool {
    asked(server).is_empty() && server.routes().contains("servers: []")
}

#[laravel::test]
async fn an_outpost_takes_over_what_its_server_serves(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "takes-over").await?;
    let (server, nas) = &lab.nas;
    // The proxy of another server goes on asking Authentik itself.
    let vps = self::server("vps", "takes-over", Some("10.213.7.1")).await?;
    let gateway = create!(Proxy { server: &vps.0 }).await?;
    guarded(&gateway, "wiki.example.com", &lab.authentik).await?;
    app.tick("reopen-guards").await?;
    assert_eq!(asked(nas), [OUTPOST.to_string()]);

    let (outpost, service) = lab.with_outpost(&app).await?;
    app.tick("reopen-guards").await?;
    assert_eq!(asked(&vps.1), [OUTPOST.to_string()]);
    assert_eq!(asked(nas), [outpost_at(server)]);

    let outpost = Outpost::find_or_fail(outpost.id).await?;
    assert_eq!(outpost.state, OutpostState::Running);
    assert_eq!(outpost.version.as_deref(), Some("2026.11.0"));
    assert!(outpost.answered_at.is_some());
    let record = AppInstall::query()
        .filter(AppInstall::service_id.eq(service.id))
        .first_or_fail()
        .await?;
    assert_eq!(record.role, InstallRole::Outpost);
    assert!(record.parent_id.is_some() && record.singleton_key.is_none());

    // Pinned to Authentik's version, on the WireGuard address only, its token nowhere in sight.
    let commands = nas.commands();
    let token = format!("token-{}", outpost.uuid);
    assert_eq!(service.variables()["OUTPOST_TOKEN"], token);
    assert!(commands.contains("ghcr.io/goauthentik/proxy:2026.11.0"), "{commands}");
    assert!(commands.contains("'10.213.7.3:9000:9000'"), "{commands}");
    assert!(!commands.contains(&token), "{commands}");
    let page = app
        .get(format!("/services/{}", service.uuid))
        .with_cookies_from(&lab.session)
        .await;
    page.assert_ok();
    assert!(!page.text().contains(&token));

    // The guard went along, and only that one.
    let given = lab.itself.given.lock().unwrap().clone();
    let slug = app::support::authentik::guard_slug;
    assert_eq!(given[&outpost.uuid.to_string()], [slug("photos.example.com")]);
    assert_eq!(given["embedded"], [slug("wiki.example.com")]);
    // Nobody needs a name for it.
    assert_eq!(
        ServiceDomain::query()
            .filter(ServiceDomain::service_id.eq(service.id))
            .count()
            .await?,
        0
    );

    Ok(())
}

#[laravel::test]
async fn an_outpost_that_stops_keeps_its_domains_closed(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "stops").await?;
    let nas = &lab.nas.1;
    let (_, service) = lab.with_outpost(&app).await?;
    let told = async || Notification::query().order_by(Notification::id.asc()).get().await;

    lab.itself.down.lock().unwrap().push(service.name.clone());
    app.tick("reopen-guards").await?;
    assert!(is_closed(nas), "it must not go on, and not ask Authentik either");
    assert_eq!(lab.state().await?, OutpostState::Unreachable);
    assert_eq!(told().await?.len(), 0, "one bad look is no news");
    let page = app.get("/apps").with_cookies_from(&lab.session).await;
    let page = serde_json::json!(page.assert_inertia().page()).to_string();
    assert!(page.contains(r#""status":"unreachable""#), "/apps says so too");
    for _ in 0..3 {
        app.tick("reopen-guards").await?;
    }
    let notes = told().await?;
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(notes[0].title, "Outpost on nas doesn't answer");
    assert!(notes[0].body.as_deref().unwrap().contains("photos.example.com"));

    lab.itself.down.lock().unwrap().clear();
    for _ in 0..2 {
        app.tick("reopen-guards").await?;
    }
    assert_eq!(asked(nas), [outpost_at(&lab.nas.0)]);
    assert_eq!(lab.state().await?, OutpostState::Running);
    let notes = told().await?;
    assert_eq!(notes.len(), 2);
    assert_eq!(notes[1].title, "Outpost on nas answers again");

    Ok(())
}

#[laravel::test]
async fn nothing_else_gets_an_outposts_address(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "address").await?;
    let (server, nas) = &lab.nas;
    let (_, mut service) = lab.with_outpost(&app).await?;
    let other = create!(Service {
        project_id: service.project_id,
        server_id: Some(server.id),
        name: "Other",
        app_name: "other-abc123",
        compose: "services:\n  web:\n    image: docker.io/library/nginx:1.27\n    ports: ['9000:80']\n",
    })
    .await?;
    let (status, log) = lab.run(&other, Action::Deploy, "deploy").await?;
    assert_eq!(status, "failed");
    assert!(log.contains("Port 9000 on nas belongs to Outpost on nas."), "{log}");

    // Nor when nobody can say what the outpost published.
    let ran = Deployment::query().filter(Deployment::service_id.eq(service.id));
    update!(ran {
        compose: Some("services: ["),
        containers: None::<String>
    })
    .await?;
    let (status, log) = lab.run(&other, Action::Deploy, "deploy").await?;
    assert_eq!(status, "failed");
    assert!(log.contains("where the proxies ask Outpost on nas"), "{log}");

    // A raw route would make the proxy itself listen there.
    let refused = app
        .post(format!("/proxies/{}/routes", lab.proxy.uuid))
        .with_cookies_from(&lab.session)
        .from("/hosts")
        .form([
            ("hostname", "raw.example.com"),
            ("target", "127.0.0.1:8081"),
            ("protocol", "tcp"),
            ("public_port", "9000"),
        ])
        .await;
    refused.assert_invalid_messages(&[("public_port", "Pick another port")]);
    assert_eq!(
        ServiceDomain::query()
            .filter(ServiceDomain::protocol.eq("tcp"))
            .count()
            .await?,
        0
    );

    // Nor does another image in the outpost's own service: its domains are closed first.
    update!(service {
        compose: service
            .compose
            .replace("image: ${IMAGE}", "image: docker.io/library/nginx:1.27")
    })
    .await?;
    lab.itself.down.lock().unwrap().push(service.name.clone());
    nas.refuses_routes();
    let (status, log) = lab.run(&service, Action::Deploy, "deploy").await?;
    assert_eq!(status, "failed", "{log}");
    assert!(log.contains("couldn't be told to stop that first"), "{log}");
    assert!(!nas.commands().contains("nginx"), "{}", nas.commands());

    nas.takes_routes();
    // In the background: it waits a minute for an outpost to answer there.
    deploys::start(&service, Action::Deploy, lab.hub.clone()).await?;
    lab.settled().await?;
    assert!(nas.commands().contains("nginx:1.27"), "{}", nas.commands());
    assert!(is_closed(nas));

    Ok(())
}

#[laravel::test]
async fn removing_an_outpost_hands_its_domains_back_first(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "remove").await?;
    let nas = &lab.nas.1;
    let (outpost, service) = lab.with_outpost(&app).await?;
    let remove = async || {
        app.delete(format!("/outposts/{}", outpost.uuid))
            .with_cookies_from(&lab.session)
            .from("/sso")
            .await
            .assert_redirect_to("/sso");
        lab.settled().await
    };

    // Not while its proxy can't be told.
    nas.goes_down();
    remove().await?;
    assert_ne!(lab.state().await?, OutpostState::Removing);
    let failed = Deployment::query()
        .filter(Deployment::action.eq("remove"))
        .first_or_fail()
        .await?;
    let log = failed.log.unwrap_or_default();
    assert!(log.contains("The proxy on nas may ask Outpost on nas"), "{log}");
    nas.comes_back();
    assert!(!nas.commands().contains("'podman' 'rm'"), "{}", nas.commands());

    app.tick("reopen-guards").await?;
    app.tick("reopen-guards").await?;
    lab.until_asked(&outpost_at(&lab.nas.0)).await;
    nas.runs(
        &format!("{}-outpost", service.app_name),
        "ghcr.io/goauthentik/proxy:2026.11.0",
    );
    let (removals, hasty) = (nas.commands().matches("'podman' 'rm'").count(), nas.hasty());
    remove().await?;
    assert_eq!(asked(nas), [OUTPOST.to_string()]);
    assert!(nas.commands().matches("'podman' 'rm'").count() > removals);
    assert_eq!(nas.hasty(), hasty, "it went while the proxy could still ask it");
    // The service goes right after its removal has ended.
    for _ in 0..200 {
        if Service::find(service.id).await?.is_none() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    // The operation has ended a moment before its service goes.
    for _ in 0..100 {
        if Service::find(service.id).await?.is_none() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(Service::find(service.id).await?.is_none());
    assert!(Outpost::find(outpost.id).await?.is_none());
    let domain = ServiceDomain::find_or_fail(lab.photos.id).await?;
    assert_eq!(domain.guarded_by_id, Some(lab.authentik.id));
    assert!(lab.forgot(&app, &outpost).await?, "Authentik still has the outpost");

    Ok(())
}

#[laravel::test]
async fn authentik_stays_while_it_has_outposts(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "core").await?;
    let mut photos = lab.photos.clone();
    update!(photos {
        authentik_id: None,
        guarded: false,
        guarded_by_id: None,
    })
    .await?;
    lab.add(&app, &[&lab.nas.0.uuid.to_string()]).await;
    lab.settled().await?;

    let response = app
        .delete(format!("/services/{}", lab.authentik.uuid))
        .with_cookies_from(&lab.session)
        .from("/sso")
        .form([("volumes", "1")])
        .await;
    response.assert_redirect_to("/sso");
    assert!(Service::find(lab.authentik.id).await?.is_some());
    let dependents = app::support::authentik::dependents(&lab.authentik).await?;
    assert_eq!(dependents, ["Outpost on nas"]);

    Ok(())
}

#[laravel::test]
async fn an_outpost_follows_its_authentik(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "follows").await?;
    let (_, service) = lab.with_outpost(&app).await?;
    let mut authentik = Service::find_or_fail(lab.authentik.id).await?;
    update!(authentik {
        compose: AUTHENTIK.replace("2026.11.0", "2026.12.0")
    })
    .await?;
    let (status, log) = lab.run(&authentik, Action::Deploy, "deploy").await?;
    assert_eq!(status, "succeeded", "{log}");
    assert!(log.contains("Redeploying Outpost on nas"), "{log}");
    lab.settled().await?;

    let service = Service::find_or_fail(service.id).await?;
    assert_eq!(service.variables()["IMAGE"], "ghcr.io/goauthentik/proxy:2026.12.0");
    lab.until_asked(&outpost_at(&lab.nas.0)).await;

    Ok(())
}

#[laravel::test]
async fn servers_that_cannot_take_one_are_refused(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "refused").await?;
    let (mut away, _) = server("away", "refused", Some("10.213.7.5")).await?;
    update!(away { status: "unreachable" }).await?;
    let (alone, _) = server("alone", "refused", None).await?;
    let nas = lab.nas.0.uuid.to_string();
    let refused = async |servers: &[&str], reason: &str| -> laravel::Result<()> {
        let answer = lab.add(&app, servers).await;
        answer.assert_invalid_messages(&[("servers", reason)]);
        assert_eq!(Outpost::query().count().await?, 0);
        Ok(())
    };

    refused(&[&nas, &away.uuid.to_string()], "was unreachable when last checked").await?;
    refused(&[&alone.uuid.to_string()], "isn't in the WireGuard network").await?;
    refused(&[&lab.home.0.uuid.to_string()], "its built-in outpost").await?;
    refused(&["local"], "Add this machine on the Servers page").await?;

    // Nothing is put into an Authentik in any state but ready.
    let mut setup = AuthentikSetup::of(&lab.authentik).await?;
    for state in [
        SetupState::Installing,
        SetupState::CreatingAdmin,
        SetupState::Verifying,
        SetupState::Incomplete,
        SetupState::Suspended,
    ] {
        update!(setup { state }).await?;
        refused(&[&nas], "Nothing new can be connected to Authentik").await?;
    }
    update!(setup {
        state: SetupState::Ready
    })
    .await?;
    lab.itself.given.lock().unwrap().clear();

    // Nor into one that turns out to be another one.
    *lab.itself.replaced.lock().unwrap() = Some("Its admin is gone.".into());
    lab.add(&app, &[&nas]).await.assert_redirect_to("/sso");
    lab.settled().await?;
    assert!(lab.itself.given.lock().unwrap().is_empty());
    let service = Service::query()
        .filter(Service::name.eq("Outpost on nas"))
        .first_or_fail()
        .await?;
    assert_eq!(service.status, "failed");
    assert!(!lab.nas.1.commands().contains("goauthentik/proxy"));
    assert_eq!(asked(&lab.nas.1), [OUTPOST.to_string()], "what was guarded stays so");

    Ok(())
}

/// An update can meet an Authentik that was last deployed before the hub kept its address.
#[laravel::test]
async fn an_authentik_that_guards_nothing_is_seen_within_a_minute(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "unseen").await?;
    lab.photos.clone().delete().await?;
    let mut setup = AuthentikSetup::of(&lab.authentik).await?;
    update!(setup { outpost: None }).await?;
    let nas = lab.nas.0.uuid.to_string();

    let answer = lab.add(&app, &[&nas]).await;
    answer.assert_invalid_messages(&[("servers", "It looks every minute")]);

    app.tick("reopen-guards").await?;
    setup.refresh().await?;
    assert_eq!(setup.outpost, Some(OUTPOST.to_string()));
    lab.add(&app, &[&nas]).await.assert_redirect_to("/sso");
    assert_eq!(Outpost::query().count().await?, 1);

    Ok(())
}

#[laravel::test]
async fn a_server_takes_only_one_outpost(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "one").await?;
    update!(Project::query() { backup_enabled: true }).await?;
    let nas = lab.nas.0.uuid.to_string();
    let (twice, once) = ([nas.as_str(), &nas], [nas.as_str()]);
    let _ = tokio::join!(lab.add(&app, &twice), lab.add(&app, &once));
    lab.settled().await?;
    assert_eq!(Outpost::query().count().await?, 1);
    let services = Service::query()
        .filter(Service::name.starts_with("Outpost"))
        .count()
        .await?;
    assert_eq!(services, 1, "the one that lost leaves nothing behind");
    assert_eq!(
        Service::query()
            .filter(Service::backup_enabled.eq(true))
            .count()
            .await?,
        0,
        "an outpost holds nothing to back up, whatever its project says"
    );
    lab.add(&app, &[&nas])
        .await
        .assert_invalid_messages(&[("servers", "already has an outpost")]);

    Ok(())
}

#[laravel::test]
async fn an_outpost_on_a_dead_server_can_be_forgotten(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "dead").await?;
    let (outpost, service) = lab.with_outpost(&app).await?;
    lab.nas.1.goes_down();
    app.delete(format!("/outposts/{}", outpost.uuid))
        .with_cookies_from(&lab.session)
        .from("/sso")
        .form([("forget", "1")])
        .await
        .assert_redirect_to("/sso");
    assert!(Service::find(service.id).await?.is_none());

    // Its proxy comes back, and asks Authentik from then on.
    lab.nas.1.comes_back();
    app.tick("reopen-guards").await?;
    lab.until_asked(&OUTPOST.to_string()).await;
    proxies::sync(&lab.hub, &mut lab.proxy.clone()).await?.unwrap();
    assert_eq!(asked(&lab.nas.1), [OUTPOST.to_string()]);

    Ok(())
}

#[laravel::test]
async fn an_outpost_that_never_answers_is_told_of(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "silent").await?;
    lab.itself.down.lock().unwrap().push("Outpost on nas".into());
    lab.add(&app, &[&lab.nas.0.uuid.to_string()]).await;
    lab.settled().await?;
    assert_eq!(
        lab.listed(&app).await["status"],
        "installing",
        "it may still be starting"
    );

    for _ in 0..3 {
        app.tick("reopen-guards").await?;
    }
    let row = lab.listed(&app).await;
    assert_eq!(row["status"], "unreachable");
    let reason = row["reason"].as_str().expect("a reason");
    assert!(
        reason.contains("never answered") && reason.contains("http://10.213.7.2:9000"),
        "{reason}"
    );
    assert_eq!(alerts().await?, ["Outpost on nas doesn't answer"]);
    let page = app.get("/apps").with_cookies_from(&lab.session).await;
    let page = serde_json::json!(page.assert_inertia().page()).to_string();
    assert!(page.contains(r#""status":"unreachable""#), "/apps says so too");
    assert_eq!(asked(&lab.nas.1), [OUTPOST.to_string()], "nothing asks it");

    lab.itself.down.lock().unwrap().clear();
    app.tick("reopen-guards").await?;
    lab.until_asked(&outpost_at(&lab.nas.0)).await;
    assert_eq!(lab.listed(&app).await["status"], "running");
    assert_eq!(
        alerts().await?,
        ["Outpost on nas doesn't answer", "Outpost on nas answers"]
    );

    Ok(())
}

/// One whose first deploy fails, because Authentik turned out to be another one.
async fn failed(app: &Application, lab: &Lab) -> laravel::Result<(Outpost, Service)> {
    *lab.itself.replaced.lock().unwrap() = Some("Its admin is gone.".into());
    lab.add(app, &[&lab.nas.0.uuid.to_string()]).await;
    lab.settled().await?;
    // It suspended the setup as well.
    *lab.itself.replaced.lock().unwrap() = None;
    let mut setup = AuthentikSetup::of(&lab.authentik).await?;
    update!(setup {
        state: SetupState::Ready
    })
    .await?;
    let outpost = Outpost::query().first_or_fail().await?;
    let service = Service::find_or_fail(outpost.service_id).await?;

    Ok((outpost, service))
}

#[laravel::test]
async fn an_outpost_that_was_never_deployed_can_be_removed(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "cancelled").await?;
    let (outpost, mut service) = failed(&app, &lab).await?;
    assert_eq!(lab.listed(&app).await["status"], "failed");

    // As after a hub that stopped between adding it and deploying it.
    Deployment::query().delete().await?;
    update!(service { status: "new" }).await?;
    let row = lab.listed(&app).await;
    assert_eq!((&row["status"], row["reason"].is_null()), (&"new".into(), true));

    let mut queued = create!(Deployment {
        service: &service,
        action: "deploy",
        status: "queued",
    })
    .await?;
    assert_eq!(lab.listed(&app).await["status"], "installing");
    deploys::cancel(&mut queued).await?;
    let row = lab.listed(&app).await;
    assert_eq!(row["status"], "new");
    assert_eq!(row["reason"], "Cancelled before it started.");

    lab.remove(&app, &outpost).await?;
    assert!(lab.forgot(&app, &outpost).await?);
    assert!(Outpost::find(outpost.id).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn a_failed_removal_does_not_put_an_outpost_in_use(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "never-worked").await?;
    let (outpost, _) = failed(&app, &lab).await?;
    lab.nas.1.goes_down();
    lab.remove(&app, &outpost).await?;
    app.tick("reopen-guards").await?;
    assert_eq!(lab.state().await?, OutpostState::Installing);
    assert_eq!(lab.listed(&app).await["status"], "failed");

    lab.nas.1.comes_back();
    let mut new = guarded(&lab.proxy, "new.example.com", &lab.authentik).await?;
    for _ in 0..100 {
        app.tick("reopen-guards").await?;
        new.refresh().await?;
        if new.guarded_by_id.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(new.guarded_by_id, Some(lab.authentik.id));
    app.tick("reopen-guards").await?;
    assert_eq!(asked(&lab.nas.1), [OUTPOST.to_string()]);
    assert!(!lab.nas.1.routes().contains("servers: []"), "{}", lab.nas.1.routes());
    assert!(alerts().await?.iter().all(|title| !title.contains("doesn't answer")));

    Ok(())
}

#[laravel::test]
async fn a_guard_is_wired_only_while_people_can_sign_in(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "wired").await?;
    lab.with_outpost(&app).await?;
    app.tick("reopen-guards").await?;
    assert_eq!(connection(&lab.photos).await?.state, State::Wired);

    lab.itself.down.lock().unwrap().push("Outpost on nas".into());
    app.tick("reopen-guards").await?;
    let line = connection(&lab.photos).await?;
    assert_eq!(line.state, State::Failed);
    let problem = line.problem.expect("a problem");
    assert!(problem.contains("Outpost on nas doesn't answer for it"), "{problem}");

    // Nobody may be led to believe that a guard there would let anyone in.
    let open = create!(ServiceDomain {
        proxy: &lab.proxy,
        hostname: "open.example.com",
        protocol: "http",
        scope: "public",
        port: 8081,
        public_port: 443,
        target_host: Some("127.0.0.1"),
    })
    .await?;
    let guard = async || {
        app.put(format!("/service-domains/{}", open.uuid))
            .with_cookies_from(&lab.session)
            .from("/hosts")
            .form([
                ("target", format!("127.0.0.1:{}", open.port)),
                ("authentik", lab.authentik.uuid.to_string()),
            ])
            .await
    };
    guard()
        .await
        .assert_invalid_messages(&[("authentik", "Outpost on nas doesn't answer")]);
    assert!(!ServiceDomain::find_or_fail(open.id).await?.is_guarded());

    lab.itself.down.lock().unwrap().clear();
    app.tick("reopen-guards").await?;
    app.tick("reopen-guards").await?;
    assert_eq!(connection(&lab.photos).await?.state, State::Wired);

    // The proxy has the last word, also about a guard that somebody asked for on its page.
    lab.nas.1.refuses_routes();
    guard().await.assert_redirect_to("/hosts");
    let row = async || SsoWiring::of(&format!("guard:{}", open.uuid)).await;
    for _ in 0..200 {
        if row().await?.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(row().await?.expect("a row").state, WiringState::Failed);
    let line = connection(&open).await?;
    assert_eq!(line.state, State::Failed);
    let problem = line.problem.expect("a problem");
    assert!(problem.contains("proxy has not applied the sign-in"), "{problem}");
    lab.nas.1.takes_routes();
    app.tick("reopen-guards").await?;
    let line = connection(&open).await?;
    assert_eq!(
        (line.state, line.problem),
        (State::Wired, None),
        "nobody has to ask again"
    );
    assert!(line.group.is_some());

    Ok(())
}

#[laravel::test]
async fn a_server_stays_while_it_has_an_outpost(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "local").await?;
    let hub = create!(Server {
        name: "hub",
        host: "127.0.0.1",
        port: 22,
        username: "podman",
        public_key: "",
        status: "ready",
        local: true,
        wg_address: Some("10.213.7.9"),
    })
    .await?;
    // Services on the hub's own machine don't name its server.
    let service = create!(Service {
        project_id: lab.authentik.project_id,
        name: "Outpost on hub",
        app_name: "outpost-hub-abc123",
        compose: "services: {}
",
    })
    .await?;
    create!(Outpost {
        service: &service,
        server: &hub,
        authentik_id: lab.authentik.id,
        state: OutpostState::Running,
    })
    .await?;

    app.delete(format!("/servers/{}", hub.uuid))
        .with_cookies_from(&lab.session)
        .from("/servers")
        .await
        .assert_redirect_to("/servers");
    assert!(Server::find(hub.id).await?.is_some());
    assert_eq!(Outpost::query().count().await?, 1);

    Ok(())
}

#[laravel::test]
async fn an_outpost_leaves_authentik_once_that_answers(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "leftover").await?;
    let (outpost, _) = lab.with_outpost(&app).await?;
    *lab.itself.unreachable.lock().unwrap() = Some("It doesn't answer.".into());
    app.delete(format!("/outposts/{}", outpost.uuid))
        .with_cookies_from(&lab.session)
        .from("/sso")
        .form([("forget", "1")])
        .await
        .assert_redirect_to("/sso");
    assert!(!lab.forgot(&app, &outpost).await?);

    *lab.itself.unreachable.lock().unwrap() = None;
    app.tick("reopen-guards").await?;
    assert!(lab.forgot(&app, &outpost).await?, "its token would go on working");

    Ok(())
}
