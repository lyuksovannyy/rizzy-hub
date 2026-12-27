//! Connecting the hub, its apps and its domains to an Authentik whose setup is ready, and to no
//! other. Stand-ins play Authentik, the servers and the address Authentik answers at.

use std::sync::Arc;
use std::time::Duration;

use app::config::hub::Hub;
use app::models::{
    AgentInstance, AppInstall, AuthentikSetup, Deployment, InstallRole, PendingAdmin, Project, Proxy, Server, Service,
    ServiceDomain, SetupState, SsoIdentity, SsoProvider, SsoWiring, User, WiringState,
};
use app::support::authentik_setup::{self, ReadyAuthentik};
use app::support::authentik_shell::{Completion, ProvenAdmin, REFUSED};
use app::support::sso_wiring::{self, Connection, State};
use app::support::{authentik, catalog, oidc, proxies};
use laravel::http::client::{self, HttpFake};
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::json;

mod fake_authentik;
mod fake_ssh;

use fake_authentik::{FakeAuthentik, OUTPOST, arguments, fake};
use fake_ssh::FakeServer;

const ISSUER: &str = "https://auth.example.com/application/o/rizzy-hub-panel/";
const ADMIN: &str = "0c9d6f3e-admin";

/// Every state in which nothing may be connected.
const NOT_READY: [SetupState; 5] = [
    SetupState::Installing,
    SetupState::CreatingAdmin,
    SetupState::Verifying,
    SetupState::Incomplete,
    SetupState::Suspended,
];

/// An Authentik, a Grafana and a T3 Code with a public name, all on one server with a proxy.
struct Lab {
    hub: Hub,
    itself: Arc<FakeAuthentik>,
    _http: HttpFake,
    machine: FakeServer,
    proxy: Proxy,
    project: Project,
    user: User,
    authentik: Service,
    grafana: Service,
    agent: Service,
    code: ServiceDomain,
    session: TestResponse,
}

/// Authentik as the hub finds it at an issuer.
fn answering(issuer: &str) -> HttpFake {
    client::fake()
        .with(
            &format!("{issuer}.well-known/openid-configuration"),
            json!({
                "issuer": issuer,
                "authorization_endpoint": "https://auth.example.com/application/o/authorize/",
                "token_endpoint": "https://auth.example.com/application/o/token/",
                "jwks_uri": format!("{issuer}jwks/"),
            }),
        )
        .with(
            &format!("{issuer}jwks/"),
            json!({ "keys": [{ "kty": "RSA", "kid": "one", "n": "AQAB", "e": "AQAB" }] }),
        )
        .prevent_stray_requests()
}

/// `test` keeps the servers of tests that run at the same time apart.
async fn lab(app: &Application, test: &str) -> laravel::Result<Lab> {
    let itself = fake(app);
    let http = answering(ISSUER);
    let machine = FakeServer::new(&format!("home-{test}.test"));
    machine.runs("grafana-abc123-grafana", "docker.io/grafana/grafana:13.0.0");
    let server = create!(Server {
        name: "home",
        host: &machine.host,
        port: 22,
        username: "podman",
        public_key: "",
        wg_address: Some("10.213.7.2"),
    })
    .await?;
    let proxy = create!(Proxy { server: &server }).await?;
    let project = create!(Project { name: "Apps" }).await?;
    let user = create!(User {
        name: "Egor",
        email: "egor@example.test",
        password: "correct-horse"
    })
    .await?;
    let authentik = create!(Service {
        project: &project,
        server_id: Some(server.id),
        name: "Authentik",
        app_name: "authentik-abc123",
        compose: "services:\n  server:\n    image: ghcr.io/goauthentik/server:2026.11.0\n    command: server\n    ports: ['${PORT}:9000']\n",
        env: Some("PORT=9000\nROOT_URL=https://auth.example.com/\n"),
        status: "running",
    })
    .await?;
    let grafana = create!(Service {
        project: &project,
        server_id: Some(server.id),
        name: "Grafana",
        app_name: "grafana-abc123",
        compose: "services:\n  grafana:\n    image: docker.io/grafana/grafana:13.0.0\n    environment:\n      GF_AUTH_GENERIC_OAUTH_CLIENT_ID: ${SSO_CLIENT_ID:-}\n",
        env: Some("ROOT_URL=https://grafana.example.com/\n"),
        status: "running",
    })
    .await?;
    let agent = t3_code(&project, &server, "T3 Code home", true).await?;
    let code = domain(&proxy, &agent, "code.example.com", "public").await?;

    let login = app
        .post("/login")
        .form([("email", "egor@example.test"), ("password", "correct-horse")])
        .await;
    let session = app
        .post("/unlock")
        .with_cookies_from(&login)
        .form([("password", "correct-horse")])
        .await;

    Ok(Lab {
        hub: app.config().section::<Hub>().clone(),
        itself,
        _http: http,
        machine,
        proxy,
        project,
        user,
        authentik,
        grafana,
        agent,
        code,
        session,
    })
}

async fn t3_code(project: &Project, server: &Server, name: &str, main: bool) -> laravel::Result<Service> {
    let service = create!(Service {
        project: project,
        server_id: Some(server.id),
        name,
        app_name: Service::app_name_for(name),
        compose: catalog::T3_CODE.compose,
        status: "running",
    })
    .await?;
    create!(AgentInstance {
        server: server,
        service: &service,
        main
    })
    .await?;
    create!(AppInstall {
        service: &service,
        app_key: "t3code",
        role: InstallRole::Instance,
    })
    .await?;

    Ok(service)
}

async fn domain(proxy: &Proxy, service: &Service, hostname: &str, scope: &str) -> laravel::Result<ServiceDomain> {
    create!(ServiceDomain {
        service_id: Some(service.id),
        proxy: proxy,
        hostname,
        protocol: "http",
        scope,
        port: 3000,
        public_port: 443,
    })
    .await
}

impl Lab {
    async fn put_in(&self, state: SetupState) -> laravel::Result<()> {
        let mut setup = AuthentikSetup::of(&self.authentik).await?;
        let proven = matches!(state, SetupState::Ready | SetupState::Suspended);
        update!(setup {
            state,
            user_id: Some(self.user.id),
            admin_uuid: proven.then(|| ADMIN.to_owned()),
            admin_username: proven.then(|| "egor".to_owned()),
            outpost: Some(OUTPOST.to_string()),
            failure: None,
            heartbeat_at: laravel::now(),
        })
        .await
    }

    async fn ready(&self) -> laravel::Result<ReadyAuthentik> {
        self.put_in(SetupState::Ready).await?;

        Ok(authentik_setup::ready(&self.authentik).await?.expect("ready"))
    }

    /// Asks for one target, or for everything, on the page.
    async fn wire(&self, app: &Application, target: Option<&str>) -> TestResponse {
        app.post(format!("/sso/{}/wirings", self.authentik.uuid))
            .with_cookies_from(&self.session)
            .from("/sso")
            .form([("target", target.unwrap_or_default())])
            .await
    }

    async fn wire_everything(&self, app: &Application) -> laravel::Result<()> {
        self.ready().await?;
        self.wire(app, None).await.assert_redirect_to("/sso");
        settled().await;
        for line in sso_wiring::connections().await? {
            assert_eq!(line.state, State::Wired, "{line:?}");
        }

        Ok(())
    }

    /// Takes the sign-in off the domain, on its page.
    async fn unguard(&self, app: &Application) {
        app.put(format!("/service-domains/{}/guard", self.code.uuid))
            .with_cookies_from(&self.session)
            .form([("authentik", "")])
            .await
            .assert_redirect();
    }

    fn app(&self) -> String {
        format!("app:{}", self.grafana.uuid)
    }

    fn guard(&self) -> String {
        format!("guard:{}", self.code.uuid)
    }

    /// Nothing reached Authentik, an app, a proxy or the hub's own sign-in.
    async fn is_untouched(&self, when: &str) -> laravel::Result<()> {
        assert!(self.itself.scripts().is_empty(), "{when}: imported into Authentik");
        assert_eq!(SsoProvider::query().count().await?, 0, "{when}");
        assert_eq!(SsoIdentity::query().count().await?, 0, "{when}");
        assert_eq!(Deployment::query().count().await?, 0, "{when}");
        let grafana = Service::find_or_fail(self.grafana.id).await?;
        assert_eq!(grafana.authentik_id, None, "{when}");
        assert_eq!(grafana.env, self.grafana.env, "{when}");
        let code = ServiceDomain::find_or_fail(self.code.id).await?;
        assert!(!code.is_guarded(), "{when}");
        assert_eq!(self.machine.routes(), "", "{when}");

        Ok(())
    }
}

/// Waits until no run has anything left to do.
async fn settled() {
    for _ in 0..1200 {
        let busy = SsoWiring::query()
            .filter(SsoWiring::state.is_in([WiringState::Queued, WiringState::Wiring]))
            .exists()
            .await
            .unwrap();
        if !busy {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let deploys = Deployment::query().get().await.unwrap();
    panic!(
        "still wiring: {:?}",
        deploys.iter().map(|d| (&d.status, &d.log)).collect::<Vec<_>>()
    );
}

async fn line(target: &str) -> laravel::Result<Connection> {
    Ok(sso_wiring::connections()
        .await?
        .into_iter()
        .find(|line| line.target == target)
        .unwrap_or_else(|| panic!("no line for {target}")))
}

async fn flashed(app: &Application, lab: &Lab, key: &str) -> Option<String> {
    let page = app.get("/sso").with_cookies_from(&lab.session).await;
    let page = json!(page.assert_inertia().page());

    page["flash"][key].as_str().map(str::to_owned)
}

#[laravel::test]
async fn a_setup_that_gets_ready_connects_everything_in_order(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "order").await?;
    lab.put_in(SetupState::Ready).await?;
    let mut setup = AuthentikSetup::of(&lab.authentik).await?;
    update!(setup { wiring_due: true }).await?;

    let report = authentik::deployed(&lab.hub, &lab.authentik).await?.expect("a report");
    assert!(report.contains("Connecting 3 to Authentik"), "{report}");
    settled().await;

    let slugs: Vec<_> = lab
        .itself
        .scripts()
        .iter()
        .map(|s| arguments(s)["access"].clone())
        .collect();
    assert_eq!(slugs[0], "rizzy-hub-panel");
    assert_eq!(slugs[1], "rizzy-grafana-abc123");
    assert_eq!(slugs.len(), 3, "{slugs:?}");

    // The hub itself, with a client nobody had to copy, and the account that ran the setup.
    let provider = SsoProvider::query().first_or_fail().await?;
    assert!(provider.enabled);
    assert_eq!(provider.issuer, ISSUER);
    assert!(provider.required_since.is_none(), "never enforced by the hub");
    let blueprint = arguments(&lab.itself.scripts()[0])["blueprint"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(blueprint.contains("sub_mode: user_uuid"));
    assert!(blueprint.contains(&provider.client_id));
    assert!(blueprint.contains(&provider.client_secret.reveal().unwrap()));
    assert!(blueprint.contains(&oidc::redirect_uri()));
    let identity = SsoIdentity::query().first_or_fail().await?;
    assert_eq!((identity.user_id, identity.subject.as_str()), (lab.user.id, ADMIN));

    // The app, deployed with its client, and the domain, whose proxy learned of it last.
    let grafana = Service::find_or_fail(lab.grafana.id).await?;
    assert_eq!(grafana.authentik_id, Some(lab.authentik.id));
    assert!(
        arguments(&lab.itself.scripts()[1])["blueprint"]
            .as_str()
            .unwrap()
            .contains(&grafana.variables()["SSO_CLIENT_ID"])
    );
    let code = ServiceDomain::find_or_fail(lab.code.id).await?;
    assert!(code.is_guarded());
    assert!(lab.machine.routes().contains("outpost.goauthentik.io"));

    // Only the admin may sign in to any of them.
    for (slug, members) in lab.itself.groups.lock().unwrap().iter() {
        assert_eq!(members, &[ADMIN], "{slug}");
    }
    for line in sso_wiring::connections().await? {
        assert_eq!(line.state, State::Wired, "{line:?}");
        assert!(line.problem.is_none(), "{line:?}");
        let url = line.group_url.expect("a group");
        assert!(
            url.starts_with("https://auth.example.com/if/admin/#/identity/groups/group-of-rizzy-"),
            "{url}"
        );
    }

    // A later deploy of Authentik starts nothing of that again.
    let report = authentik::deployed(&lab.hub, &lab.authentik).await?.expect("a report");
    assert!(!report.contains("Connecting"), "{report}");

    Ok(())
}

#[laravel::test]
async fn nothing_is_imported_before_the_setup_is_ready(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "gate").await?;

    for state in NOT_READY {
        lab.put_in(state).await?;
        let mut setup = AuthentikSetup::of(&lab.authentik).await?;
        update!(setup { wiring_due: true }).await?;

        for target in [None, Some("panel"), Some(&*lab.app()), Some(&*lab.guard())] {
            lab.wire(&app, target).await.assert_redirect_to("/sso");
            let message = flashed(&app, &lab, "error").await.unwrap_or_default();
            assert!(
                message.contains("Nothing new can be connected"),
                "{state:?} {target:?}: {message}"
            );
        }
        assert_eq!(SsoWiring::query().count().await?, 0, "{state:?}");
        sso_wiring::resume(&lab.hub).await?;
        lab.is_untouched(&format!("{state:?}")).await?;
        for line in sso_wiring::connections().await? {
            assert_eq!(line.state, State::WaitingForAuthentik, "{state:?}");
            assert!(line.blocked.is_some(), "{state:?}");
        }

        // What an earlier hub left halfway isn't carried on with either.
        create!(SsoWiring {
            target: lab.app(),
            authentik_id: lab.authentik.id,
            service_id: Some(lab.grafana.id),
            state: WiringState::Wiring,
            runner: Some("web-gone/1"),
            heartbeat_at: laravel::now().timestamp() - Duration::from_secs(600),
        })
        .await?;
        sso_wiring::resume(&lab.hub).await?;
        lab.is_untouched(&format!("{state:?} after a restart")).await?;
        let row = SsoWiring::of(&lab.app()).await?.expect("the row");
        assert_eq!(row.state, WiringState::Failed, "{state:?}");
        row.delete().await?;
    }

    Ok(())
}

#[laravel::test]
async fn nothing_is_imported_into_an_authentik_that_took_the_place_of_the_proven_one(
    app: Application,
) -> laravel::Result<()> {
    let lab = lab(&app, "replaced").await?;
    lab.ready().await?;
    *lab.itself.replaced.lock().unwrap() = Some("another database".into());

    lab.wire(&app, None).await.assert_redirect_to("/sso");
    settled().await;

    lab.is_untouched("replaced").await?;
    assert_eq!(AuthentikSetup::of(&lab.authentik).await?.state, SetupState::Suspended);
    for row in SsoWiring::query().get().await? {
        assert_eq!(row.state, WiringState::Failed);
        assert!(row.problem.is_some(), "{row:?}");
    }

    Ok(())
}

#[laravel::test]
async fn nothing_is_imported_into_an_authentik_that_does_not_answer(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "silent").await?;
    lab.ready().await?;
    *lab.itself.unreachable.lock().unwrap() = Some(format!("starting up\n{REFUSED} no route to it"));

    lab.wire(&app, None).await.assert_redirect_to("/sso");
    settled().await;

    lab.is_untouched("silent").await?;
    for target in ["panel".to_owned(), lab.app(), lab.guard()] {
        assert_eq!(
            line(&target).await?.problem.as_deref(),
            Some("Authentik didn't confirm that it is ready, so nothing was sent to it. no route to it"),
            "{target}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn a_target_that_fails_says_why_and_can_be_wired_again(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "again").await?;
    lab.ready().await?;
    *lab.itself.refuses_import.lock().unwrap() = Some("client_id: too short".into());

    lab.wire(&app, None).await;
    settled().await;

    for target in ["panel".to_owned(), lab.app(), lab.guard()] {
        let line = line(&target).await?;
        assert_eq!(line.state, State::Failed, "{target}");
        assert!(line.problem.unwrap().contains("client_id: too short"), "{target}");
    }
    assert!(
        !SsoProvider::query().first_or_fail().await?.enabled,
        "no button that can't work"
    );
    let code = ServiceDomain::find_or_fail(lab.code.id).await?;
    assert!(!code.is_guarded(), "a domain nobody could sign in to stays as it was");

    *lab.itself.refuses_import.lock().unwrap() = None;
    let first = SsoProvider::query().first_or_fail().await?;
    lab.wire(&app, Some("panel")).await;
    settled().await;
    assert_eq!(line("panel").await?.state, State::Wired);
    assert_eq!(line(&lab.app()).await?.state, State::Failed, "only what was asked for");
    let provider = SsoProvider::query().first_or_fail().await?;
    assert_eq!(
        (provider.id, provider.client_id),
        (first.id, first.client_id),
        "carried on with"
    );

    lab.wire(&app, Some(&lab.app())).await;
    lab.wire(&app, Some(&lab.guard())).await;
    settled().await;
    for line in sso_wiring::connections().await? {
        assert_eq!(line.state, State::Wired, "{line:?}");
    }

    Ok(())
}

#[laravel::test]
async fn a_guard_is_wired_once_its_proxy_took_it(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "late").await?;
    lab.ready().await?;
    lab.machine.goes_down();

    lab.wire(&app, Some(&lab.guard())).await;
    settled().await;
    let guard = line(&lab.guard()).await?;
    assert_eq!(guard.state, State::Failed, "{guard:?}");
    assert!(guard.problem.unwrap().contains("proxy has not applied the sign-in"));

    lab.machine.comes_back();
    lab.wire(&app, Some(&lab.guard())).await;
    settled().await;
    assert_eq!(line(&lab.guard()).await?.state, State::Wired);
    assert!(lab.machine.routes().contains("outpost.goauthentik.io"));

    Ok(())
}

#[laravel::test]
async fn a_guard_is_wired_once_the_outpost_knows_the_domain(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "unheard").await?;
    lab.ready().await?;
    *lab.itself.unheard.lock().unwrap() = vec![lab.code.hostname.clone()];

    lab.wire(&app, Some(&lab.guard())).await;
    while !ServiceDomain::find_or_fail(lab.code.id).await?.is_guarded() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    proxies::sync(&lab.hub, &mut lab.proxy.clone()).await?.unwrap();
    assert_eq!(line(&lab.guard()).await?.state, State::Wiring);
    let routes = lab.machine.routes();
    assert!(!routes.contains("outpost.goauthentik.io"), "visitors would meet a 404");
    assert!(!routes.contains("servers: []"), "it was open, and stays so meanwhile");

    lab.itself.unheard.lock().unwrap().clear();
    settled().await;
    assert_eq!(line(&lab.guard()).await?.state, State::Wired);
    assert!(lab.machine.routes().contains("outpost.goauthentik.io"));

    Ok(())
}

#[laravel::test]
async fn a_run_that_was_cut_off_is_carried_on(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "cut").await?;
    lab.ready().await?;
    let cut_off = async |target: &str| {
        create!(SsoWiring {
            target,
            authentik_id: lab.authentik.id,
            state: WiringState::Queued,
            runner: Some("web-gone/1"),
            heartbeat_at: laravel::now().timestamp() - Duration::from_secs(600),
        })
        .await
    };
    cut_off("panel").await?;
    assert!(sso_wiring::has_leftovers().await?);

    sso_wiring::resume(&lab.hub).await?;

    assert_eq!(line("panel").await?.state, State::Wired);
    assert_eq!(
        line(&lab.app()).await?.state,
        State::NotWired,
        "it wasn't part of that run"
    );
    assert!(!sso_wiring::has_leftovers().await?);

    Ok(())
}

#[laravel::test]
async fn one_thing_is_never_wired_twice_at_once(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "twice").await?;
    let ready = lab.ready().await?;
    let pause = Arc::new(tokio::sync::Barrier::new(2));
    *lab.itself.pauses_at.lock().unwrap() = Some(("apply", Arc::clone(&pause)));
    let panel = ["panel".to_owned()];

    assert_eq!(sso_wiring::start(&lab.hub, &ready, &panel).await?, Ok(1));
    pause.wait().await;
    assert_eq!(sso_wiring::start(&lab.hub, &ready, &panel).await?, Ok(0));
    assert_eq!(line("panel").await?.state, State::Wiring);
    *lab.itself.pauses_at.lock().unwrap() = None;
    pause.wait().await;
    settled().await;

    assert_eq!(lab.itself.scripts().len(), 1);
    assert_eq!(SsoProvider::query().count().await?, 1);

    Ok(())
}

#[laravel::test]
async fn what_was_disconnected_stays_so_until_it_is_asked_for(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "off").await?;
    lab.wire_everything(&app).await?;

    app.delete(format!("/services/{}/sign-in", lab.grafana.uuid))
        .with_cookies_from(&lab.session)
        .await
        .assert_redirect();
    app.put(format!("/service-domains/{}/guard", lab.code.uuid))
        .with_cookies_from(&lab.session)
        .form([("authentik", "")])
        .await
        .assert_redirect();
    for target in [lab.app(), lab.guard()] {
        assert_eq!(line(&target).await?.state, State::NotWired, "{target}");
    }

    lab.wire(&app, None).await;
    settled().await;
    for target in [lab.app(), lab.guard()] {
        assert_eq!(line(&target).await?.state, State::NotWired, "{target}");
    }
    lab.wire(&app, Some(&lab.guard())).await;
    settled().await;
    assert_eq!(line(&lab.guard()).await?.state, State::Wired);

    Ok(())
}

#[laravel::test]
async fn what_was_disconnected_while_it_waited_or_had_failed_stays_so(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "off-early").await?;
    lab.wire_everything(&app).await?;
    let ready = lab.ready().await?;
    let guard = [lab.guard()];
    let is_off = async |when: &str| {
        settled().await;
        let line = line(&lab.guard()).await?;
        assert_eq!((line.state, line.off), (State::NotWired, true), "{when}: {line:?}");
        assert!(
            !ServiceDomain::find_or_fail(lab.code.id).await?.is_guarded(),
            "{when}: guarded again"
        );
        Ok::<_, laravel::Error>(())
    };

    // The run is busy with the hub, and the domain waits for its turn.
    let pause = Arc::new(tokio::sync::Barrier::new(2));
    *lab.itself.pauses_at.lock().unwrap() = Some(("apply", Arc::clone(&pause)));
    let both = ["panel".to_owned(), lab.guard()];
    assert_eq!(sso_wiring::start(&lab.hub, &ready, &both).await?, Ok(2));
    pause.wait().await;
    *lab.itself.pauses_at.lock().unwrap() = None;
    assert_eq!(line(&lab.guard()).await?.state, State::Queued);
    lab.unguard(&app).await;
    pause.wait().await;
    is_off("queued").await?;

    // The run has it already, and asks Authentik who it is.
    assert_eq!(sso_wiring::start(&lab.hub, &ready, &guard).await?, Ok(1));
    settled().await;
    *lab.itself.pauses_at.lock().unwrap() = Some(("identify", Arc::clone(&pause)));
    assert_eq!(sso_wiring::start(&lab.hub, &ready, &guard).await?, Ok(1));
    pause.wait().await;
    *lab.itself.pauses_at.lock().unwrap() = None;
    lab.unguard(&app).await;
    pause.wait().await;
    is_off("being wired").await?;

    // Its last wiring failed, and it stayed guarded.
    assert_eq!(sso_wiring::start(&lab.hub, &ready, &guard).await?, Ok(1));
    settled().await;
    *lab.itself.unreachable.lock().unwrap() = Some(format!("{REFUSED} no route to it"));
    assert_eq!(sso_wiring::start(&lab.hub, &ready, &guard).await?, Ok(1));
    settled().await;
    assert_eq!(line(&lab.guard()).await?.state, State::Failed);
    lab.unguard(&app).await;
    *lab.itself.unreachable.lock().unwrap() = None;
    is_off("failed").await?;
    lab.wire(&app, None).await;
    is_off("everything was wired").await?;

    Ok(())
}

#[laravel::test]
async fn an_app_disconnected_while_it_is_wired_is_not_linked_again(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "off-app").await?;
    lab.wire_everything(&app).await?;
    let ready = lab.ready().await?;

    let pause = Arc::new(tokio::sync::Barrier::new(2));
    *lab.itself.pauses_at.lock().unwrap() = Some(("identify", Arc::clone(&pause)));
    assert_eq!(sso_wiring::start(&lab.hub, &ready, &[lab.app()]).await?, Ok(1));
    pause.wait().await;
    *lab.itself.pauses_at.lock().unwrap() = None;
    app.delete(format!("/services/{}/sign-in", lab.grafana.uuid))
        .with_cookies_from(&lab.session)
        .await
        .assert_redirect();
    pause.wait().await;
    // The run waits for the deploy that takes the sign-in out, and looks again three seconds later.
    tokio::time::sleep(Duration::from_secs(5)).await;
    settled().await;

    assert_eq!(Service::find_or_fail(lab.grafana.id).await?.authentik_id, None);
    let line = line(&lab.app()).await?;
    assert_eq!((line.state, line.off), (State::NotWired, true), "{line:?}");

    Ok(())
}

/// Grafana and the domain are connected as a hub from before groups left them.
#[laravel::test]
async fn what_was_open_to_everybody_is_limited_only_when_somebody_asks(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "open").await?;
    lab.ready().await?;
    let (mut grafana, mut code) = (lab.grafana.clone(), lab.code.clone());
    update!(grafana {
        env: Some("ROOT_URL=https://grafana.example.com/\nSSO_CLIENT_ID=id\nSSO_CLIENT_SECRET=secret\nSSO_URL=https://auth.example.com/\nSSO_SLUG=rizzy-grafana-abc123\n"),
        authentik_id: Some(lab.authentik.id),
    })
    .await?;
    let guard = authentik::guard_slug(&code.hostname);
    update!(code {
        authentik_id: Some(lab.authentik.id),
        guarded: true,
        guard_slug: Some(guard.clone()),
        guarded_by_id: Some(lab.authentik.id),
    })
    .await?;
    *lab.itself.open.lock().unwrap() = vec!["rizzy-grafana-abc123".into(), guard];
    let is_open = async |when: &str| {
        for target in [lab.app(), lab.guard()] {
            let line = line(&target).await?;
            assert_eq!((line.state, &line.group), (State::Wired, &None), "{when}: {line:?}");
            assert!(line.problem.unwrap().contains("Every account in Authentik"), "{when}");
        }
        assert_eq!(lab.itself.open.lock().unwrap().len(), 2, "{when}");
        Ok::<_, laravel::Error>(())
    };

    for _ in 0..2 {
        let report = authentik::deployed(&lab.hub, &lab.authentik).await?.expect("a report");
        assert!(
            report.contains("Grafana: signs in through Authentik, for everyone"),
            "{report}"
        );
        is_open("Authentik was deployed").await?;
    }
    authentik::deployed(&lab.hub, &grafana).await?;
    is_open("the app was deployed").await?;
    lab.wire(&app, None).await;
    settled().await;
    assert_eq!(line("panel").await?.state, State::Wired);
    is_open("everything was wired").await?;

    // Its last push failed, and wiring everything makes up for that without the limit.
    *lab.itself.unreachable.lock().unwrap() = Some(format!("{REFUSED} no route to it"));
    authentik::deployed(&lab.hub, &grafana).await?;
    assert_eq!(line(&lab.app()).await?.state, State::Failed);
    *lab.itself.unreachable.lock().unwrap() = None;
    lab.wire(&app, None).await;
    settled().await;
    is_open("a failed one was wired with everything").await?;

    for target in [lab.app(), lab.guard()] {
        lab.wire(&app, Some(&target)).await;
        settled().await;
        let line = line(&target).await?;
        assert_eq!(line.state, State::Wired, "{line:?}");
        assert!(line.group.is_some() && line.problem.is_none(), "{line:?}");
    }
    assert!(lab.itself.open.lock().unwrap().is_empty());
    authentik::deployed(&lab.hub, &lab.authentik).await?;
    assert!(line(&lab.app()).await?.group.is_some(), "it stays limited");

    Ok(())
}

#[laravel::test]
async fn people_added_to_a_group_stay_in_it(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "group").await?;
    lab.wire_everything(&app).await?;
    let slug = "rizzy-grafana-abc123";
    let members = || lab.itself.groups.lock().unwrap()[slug].clone();
    assert_eq!(members(), [ADMIN]);

    *lab.itself.groups.lock().unwrap().get_mut(slug).unwrap() = vec!["a friend".into()];
    lab.wire(&app, Some(&lab.app())).await;
    settled().await;

    assert_eq!(members(), ["a friend"], "wiring again changes nobody");
    assert_eq!(
        Deployment::query().count().await?,
        1,
        "nor does it deploy the app again"
    );

    Ok(())
}

#[laravel::test]
async fn removing_a_wired_app_takes_its_client_and_group_along(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "remove").await?;
    lab.wire_everything(&app).await?;
    let before = lab.itself.scripts().len();

    app.delete(format!("/services/{}", lab.grafana.uuid))
        .with_cookies_from(&lab.session)
        .form([("forget", "true")])
        .await
        .assert_redirect();
    for _ in 0..100 {
        if lab.itself.scripts().len() > before {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let removal = arguments(lab.itself.scripts().last().unwrap());
    assert_eq!(removal["forget"], "rizzy-grafana-abc123");
    assert!(removal["blueprint"].as_str().unwrap().contains("state: absent"));
    assert!(!lab.itself.groups.lock().unwrap().contains_key("rizzy-grafana-abc123"));
    assert!(SsoWiring::of(&lab.app()).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn the_hubs_own_sign_in_stays_while_it_is_the_only_way_in(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "enforced").await?;
    lab.wire_everything(&app).await?;
    let mut provider = SsoProvider::query().first_or_fail().await?;
    update!(provider {
        required_since: laravel::now().timestamp()
    })
    .await?;
    let row = SsoWiring::of("panel").await?.expect("the row");
    let disconnect = async || {
        app.delete(format!("/sso-wirings/{}", row.uuid))
            .with_cookies_from(&lab.session)
            .await
            .assert_redirect_to("/sso");
    };
    let scripts = lab.itself.scripts().len();

    disconnect().await;
    assert!(flashed(&app, &lab, "error").await.unwrap().contains("the way in"));
    authentik::forget_panel(&lab.hub, &lab.authentik).await.unwrap();
    assert!(SsoProvider::find(provider.id).await?.is_some());
    assert_eq!(lab.itself.scripts().len(), scripts, "Authentik keeps the hub's client");

    // An address that changed doesn't touch it either.
    let mut authentik = lab.authentik.clone();
    update!(authentik {
        env: Some("PORT=9000\nROOT_URL=https://login.example.com/\n")
    })
    .await?;
    lab.wire(&app, Some("panel")).await;
    settled().await;
    let panel = line("panel").await?;
    assert_eq!(panel.state, State::Failed);
    assert!(panel.problem.unwrap().contains("Password logins are off"));
    provider.refresh().await?;
    assert_eq!(provider.issuer, ISSUER);

    app.command("hub:sso-off").await.assert_successful();
    app.post("/login")
        .form([("email", "egor@example.test"), ("password", "correct-horse")])
        .await
        .assert_redirect_to("/");
    disconnect().await;
    assert_eq!(SsoProvider::query().count().await?, 0);
    assert_eq!(line("panel").await?.state, State::NotWired);
    for _ in 0..100 {
        if lab.itself.scripts().len() > scripts {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        arguments(lab.itself.scripts().last().unwrap())["forget"],
        "rizzy-hub-panel"
    );

    Ok(())
}

#[laravel::test]
async fn the_hub_follows_authentik_to_a_new_address(app: Application) -> laravel::Result<()> {
    let mut lab = lab(&app, "moved").await?;
    lab.wire_everything(&app).await?;
    let provider = SsoProvider::query().first_or_fail().await?;
    let moved = "https://login.example.com/application/o/rizzy-hub-panel/";
    lab._http = answering(moved);
    let mut authentik = lab.authentik.clone();
    update!(authentik {
        env: Some("PORT=9000\nROOT_URL=https://login.example.com/\n")
    })
    .await?;
    assert!(line("panel").await?.problem.unwrap().contains("changed since"));

    authentik::deployed(&lab.hub, &authentik).await?;
    settled().await;

    assert_eq!(line("panel").await?.state, State::Wired);
    let now = SsoProvider::find_or_fail(provider.id).await?;
    assert_eq!(now.issuer, moved);
    assert_eq!(now.client_id, provider.client_id);
    assert_eq!(
        SsoIdentity::query().count().await?,
        1,
        "the same person at the same Authentik"
    );

    Ok(())
}

#[laravel::test]
async fn only_the_account_that_ran_the_setup_is_linked(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "identity").await?;
    lab.ready().await?;
    let mut setup = AuthentikSetup::of(&lab.authentik).await?;
    update!(setup { user_id: None }).await?;

    lab.wire(&app, Some("panel")).await;
    settled().await;

    // The email is the same, and that says nothing.
    let panel = line("panel").await?;
    assert_eq!(panel.state, State::Wired);
    assert!(panel.problem.unwrap().contains("linked nobody"));
    assert_eq!(SsoIdentity::query().count().await?, 0);

    // Nor does the hub take a link from the account that has it.
    let friend = create!(User {
        name: "Friend",
        email: "friend@example.test",
        password: "correct-horse"
    })
    .await?;
    let provider = SsoProvider::query().first_or_fail().await?;
    create!(SsoIdentity {
        user: &friend,
        sso_provider: &provider,
        subject: ADMIN,
        linked_at: laravel::now().timestamp(),
    })
    .await?;
    update!(setup {
        user_id: Some(lab.user.id)
    })
    .await?;
    lab.wire(&app, Some("panel")).await;
    settled().await;
    assert!(line("panel").await?.problem.unwrap().contains("another hub account"));
    let identity = SsoIdentity::query().first_or_fail().await?;
    assert_eq!(identity.user_id, friend.id);

    Ok(())
}

/// The setup was completed in Authentik, but the hub doesn't know: it stopped right before writing
/// it down, or was restored from a backup.
#[laravel::test]
async fn an_admin_taken_back_is_linked_only_to_the_account_that_made_it(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "two-accounts").await?;
    let friend = create!(User {
        name: "Friend",
        email: "friend@example.test",
        password: "correct-horse"
    })
    .await?;
    let made_by = |made_by: Option<&User>| {
        *lab.itself.completed.lock().unwrap() = Completion::By(ProvenAdmin {
            uuid: ADMIN.into(),
            username: "egor".into(),
            made_by: made_by.map(|user| user.uuid.to_string()),
        });
    };
    let finish = async |user: &User| {
        lab.put_in(SetupState::Incomplete).await?;
        let admin = PendingAdmin {
            username: "typed".into(),
            name: "Typed".into(),
            email: "typed@example.test".into(),
            password: "long enough one".into(),
            user_id: Some(user.id),
        };
        authentik_setup::finish(&lab.hub, &lab.authentik, admin).await?.unwrap();
        for _ in 0..200 {
            let setup = AuthentikSetup::of(&lab.authentik).await?;
            if setup.state == SetupState::Ready && !setup.wiring_due {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        settled().await;
        assert_eq!(AuthentikSetup::of(&lab.authentik).await?.state, SetupState::Ready);
        assert_eq!(line("panel").await?.state, State::Wired);
        Ok::<_, laravel::Error>(())
    };

    // Another account finishes it, or one that the admin doesn't say made it.
    for maker in [Some(&lab.user), None] {
        made_by(maker);
        finish(&friend).await?;
        assert_eq!(SsoIdentity::query().count().await?, 0, "{maker:?}");
        assert!(line("panel").await?.problem.unwrap().contains("linked nobody"));
    }

    // So does a hub restored from before that account's turn.
    made_by(Some(&friend));
    lab.put_in(SetupState::Incomplete).await?;
    authentik::deployed(&lab.hub, &lab.authentik).await?;
    settled().await;
    lab.wire(&app, Some("panel")).await;
    settled().await;
    assert_eq!(SsoIdentity::query().count().await?, 0);

    made_by(Some(&lab.user));
    finish(&lab.user).await?;
    lab.wire(&app, Some("panel")).await;
    settled().await;
    let identity = SsoIdentity::query().first_or_fail().await?;
    assert_eq!((identity.user_id, identity.subject.as_str()), (lab.user.id, ADMIN));

    Ok(())
}

#[laravel::test]
async fn a_removed_authentik_takes_the_hubs_sign_in_provider_along(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "gone").await?;
    lab.wire_everything(&app).await?;
    let mut provider = SsoProvider::query().first_or_fail().await?;
    update!(provider { enabled: false }).await?;
    // Another account's provider at another place stays.
    create!(SsoProvider {
        name: "Other",
        issuer: "https://login.example.org/",
        client_id: "id",
        client_secret: "secret",
        scopes: "openid",
        enabled: true,
        on_local_network: Some(false),
    })
    .await?;
    let mut grafana = Service::find_or_fail(lab.grafana.id).await?;
    authentik::unlink(&mut grafana).await?;
    lab.unguard(&app).await;

    app.delete(format!("/services/{}", lab.authentik.uuid))
        .with_cookies_from(&lab.session)
        .form([("forget", "true")])
        .await
        .assert_redirect();

    assert!(Service::find(lab.authentik.id).await?.is_none());
    assert!(
        SsoProvider::find(provider.id).await?.is_none(),
        "its accounts are gone too"
    );
    assert_eq!(SsoIdentity::query().count().await?, 0);
    assert_eq!(SsoProvider::query().count().await?, 1);

    Ok(())
}

#[laravel::test]
async fn t3_code_is_guarded_on_a_public_name_only(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "agents").await?;
    let second = create!(Server {
        name: "second",
        host: "127.0.0.1",
        port: 1,
        username: "podman",
        public_key: "",
        wg_address: Some("10.213.7.3"),
    })
    .await?;
    let nameless = t3_code(&lab.project, &second, "T3 Code second", false).await?;
    let internal = domain(&lab.proxy, &nameless, "ai-second.internal", "internal").await?;
    // A raw port on an .internal name is no address the other one can use.
    let mut raw = domain(&lab.proxy, &lab.agent, "ai-raw.internal", "internal").await?;
    update!(raw {
        protocol: "tcp",
        public_port: 3000
    })
    .await?;
    lab.ready().await?;

    lab.wire(&app, None).await;
    settled().await;

    // The other one reaches it by its public name alone, so a guard would cut the link.
    let public = line(&lab.guard()).await?;
    assert_eq!(public.state, State::NotWired);
    assert!(public.blocked.unwrap().contains("cut their link"));
    // One without a public name has nothing to connect, so it isn't listed.
    let lines = sso_wiring::connections().await?;
    assert!(lines.iter().all(|line| line.service != Some(nameless.uuid)));
    for id in [lab.code.id, internal.id] {
        assert!(!ServiceDomain::find_or_fail(id).await?.is_guarded());
    }

    domain(&lab.proxy, &lab.agent, "ai-home.internal", "internal").await?;
    lab.wire(&app, None).await;
    settled().await;
    assert!(ServiceDomain::find_or_fail(lab.code.id).await?.is_guarded());
    assert!(!ServiceDomain::find_or_fail(internal.id).await?.is_guarded());

    Ok(())
}

#[laravel::test]
async fn the_hub_signs_in_over_https_and_finds_its_authentik_behind_its_own_proxy(
    app: Application,
) -> laravel::Result<()> {
    let mut lab = lab(&app, "internal").await?;
    let mut authentik = lab.authentik.clone();
    update!(authentik {
        env: Some("PORT=9000\nROOT_URL=http://10.213.7.2:9000/\n")
    })
    .await?;
    lab.ready().await?;

    lab.wire(&app, Some("panel")).await;
    settled().await;
    let panel = line("panel").await?;
    assert_eq!(panel.state, State::Failed);
    assert!(panel.problem.unwrap().contains("has no https address"));
    assert!(lab.itself.scripts().is_empty());
    assert_eq!(SsoProvider::query().count().await?, 0);

    // The hub made this name and its certificate itself, so it needs no DNS and no public CA.
    domain(&lab.proxy, &lab.authentik, "apps-authentik.internal", "internal").await?;
    let issuer = "https://apps-authentik.internal/application/o/rizzy-hub-panel/";
    lab._http = answering(issuer);
    lab.wire(&app, Some("panel")).await;
    settled().await;
    let panel = line("panel").await?;
    assert_eq!(panel.state, State::Wired, "{panel:?}");
    let mut provider = SsoProvider::query().first_or_fail().await?;
    assert_eq!(provider.issuer, issuer);
    let access = provider.access().await?;
    assert!(!access.local_networks, "no network as a whole");
    let own = access.own.expect("the hub's own");
    assert_eq!(own.name, "apps-authentik.internal");
    assert_eq!(own.addresses, [std::net::IpAddr::from([10, 213, 7, 2])]);
    assert!(own.authority.is_some_and(|pem| pem.contains("BEGIN CERTIFICATE")));

    // A provider somebody added gets nothing of that, whatever it calls itself.
    let mut other = create!(SsoProvider {
        name: "Other",
        issuer: "https://apps-authentik.internal/other/",
        client_id: "id",
        client_secret: "secret",
        scopes: "openid",
        enabled: true,
        on_local_network: Some(false),
    })
    .await?;
    assert!(other.access().await?.own.is_none());

    Ok(())
}

#[laravel::test]
async fn an_app_that_is_stopped_is_left_alone(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "stopped").await?;
    lab.ready().await?;
    let mut grafana = lab.grafana.clone();
    update!(grafana { status: "stopped" }).await?;

    lab.wire(&app, Some(&lab.app())).await;
    settled().await;

    let line = line(&lab.app()).await?;
    assert_eq!(line.state, State::Failed);
    assert!(line.problem.unwrap().contains("isn't running"));
    assert_eq!(Deployment::query().count().await?, 0);
    assert_eq!(Service::find_or_fail(grafana.id).await?.authentik_id, None);

    Ok(())
}

#[laravel::test]
async fn the_page_lists_what_signs_in_and_keeps_secrets_to_itself(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "page").await?;
    lab.wire_everything(&app).await?;
    let mut grafana = Service::find_or_fail(lab.grafana.id).await?;
    update!(grafana {
        icon: Some("chart".to_owned()),
        color: Some("teal".to_owned())
    })
    .await?;

    let page = app.get("/sso").with_cookies_from(&lab.session).await;
    page.assert_inertia()
        .component("Sso/Show")
        .has_count("connections", 3)
        .equals("wiring_runs", false)
        .equals("connections.0.target", "panel")
        .equals("connections.0.state", "wired")
        .equals("connections.0.group", "rizzy-hub-panel")
        .equals("connections.1.app", "grafana")
        .equals("connections.1.icon", "chart")
        .equals("connections.1.color", "teal")
        .equals("connections.2.kind", "guard");
    let text = page.text();
    let provider = SsoProvider::query().first_or_fail().await?;
    assert!(!text.contains(&grafana.variables()["SSO_CLIENT_SECRET"]));
    assert!(!text.contains(&provider.client_secret.reveal().unwrap()));

    Ok(())
}
