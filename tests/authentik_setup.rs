//! Authentik's setup and the gate it puts in front of everything that connects to it. A stand-in
//! answers for Authentik itself.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use app::config::hub::Hub;
use app::models::{
    AuthentikSetup, Deployment, PendingAdmin, Project, Proxy, Server, Service, ServiceDomain, SetupState, User,
};
use app::support::authentik_shell::{Answer, AuthentikShell, Completion, Identity, ProvenAdmin};
use app::support::deploys::{self, Action};
use app::support::authentik_setup::NextStep;
use app::support::{authentik, authentik_setup, guards, proxies};
use laravel::model::{create, update};
use laravel::str::{Uuid, uuid7};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

/// Every state in which nothing may be connected.
const NOT_READY: [SetupState; 5] = [
    SetupState::Installing,
    SetupState::CreatingAdmin,
    SetupState::Verifying,
    SetupState::Incomplete,
    SetupState::Suspended,
];

/// An Authentik that keeps its answers and counts what was asked of it.
struct FakeAuthentik {
    people: Mutex<bool>,
    refuses_admin: Mutex<Option<String>>,
    forgets_admin: Mutex<Option<String>>,
    keeps_akadmin: Mutex<Option<String>>,
    never_starts: Mutex<Option<String>>,
    replaced: Mutex<Option<String>>,
    akadmin_replaced_by: Mutex<Vec<String>>,
    /// Usernames with the password each was made with.
    admins: Mutex<Vec<(String, String)>>,
    scripts: Mutex<Vec<String>>,
    completed: Mutex<Completion>,
    /// Waits here twice, for a test to change things in between.
    pauses_at: Mutex<Option<(&'static str, Arc<tokio::sync::Barrier>)>>,
    outpost: Mutex<Result<Option<SocketAddrV4>, String>>,
}

const OUTPOST: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(10, 213, 7, 2), 9000);

impl Default for FakeAuthentik {
    fn default() -> Self {
        Self {
            people: Mutex::default(),
            refuses_admin: Mutex::default(),
            forgets_admin: Mutex::default(),
            keeps_akadmin: Mutex::default(),
            never_starts: Mutex::default(),
            replaced: Mutex::default(),
            akadmin_replaced_by: Mutex::default(),
            admins: Mutex::default(),
            scripts: Mutex::default(),
            completed: Mutex::default(),
            pauses_at: Mutex::default(),
            outpost: Mutex::new(Ok(Some(OUTPOST))),
        }
    }
}

impl FakeAuthentik {
    fn admins(&self) -> Vec<(String, String)> {
        self.admins.lock().unwrap().clone()
    }

    fn pause(&self, at: &str) -> impl Future<Output = ()> + Send + 'static {
        let pause = self.pauses_at.lock().unwrap().clone().filter(|(here, _)| *here == at);
        async move {
            if let Some((_, pause)) = pause {
                pause.wait().await;
                pause.wait().await;
            }
        }
    }

    fn scripts(&self) -> Vec<String> {
        self.scripts.lock().unwrap().clone()
    }
}

fn answer<'a, T: Send + 'a>(value: Result<T, String>) -> Answer<'a, T> {
    Box::pin(async move { value })
}

impl AuthentikShell for FakeAuthentik {
    fn started<'a>(&'a self, _: &'a Hub, _: &'a Service) -> Answer<'a, ()> {
        answer(match self.never_starts.lock().unwrap().clone() {
            Some(error) => Err(error),
            None => Ok(()),
        })
    }

    fn is_pristine<'a>(&'a self, _: &'a Hub, _: &'a Service, _: &'a str) -> Answer<'a, bool> {
        answer(Ok(!*self.people.lock().unwrap()))
    }

    fn completed<'a>(&'a self, _: &'a Hub, _: &'a Service, _: &'a str) -> Answer<'a, Completion> {
        answer(Ok(self.completed.lock().unwrap().clone()))
    }

    fn create_admin<'a>(
        &'a self,
        _: &'a Hub,
        _: &'a Service,
        admin: &'a PendingAdmin,
        _: &'a str,
        _: Uuid,
    ) -> Answer<'a, ()> {
        if let Some(error) = self.refuses_admin.lock().unwrap().clone() {
            return answer(Err(error));
        }
        self.admins
            .lock()
            .unwrap()
            .push((admin.username.clone(), admin.password.clone()));
        let pause = self.pause("create");
        Box::pin(async move {
            pause.await;
            Ok(())
        })
    }

    fn verify_admin<'a>(&'a self, _: &'a Hub, _: &'a Service, _: &'a PendingAdmin, _: &'a str) -> Answer<'a, String> {
        answer(match self.forgets_admin.lock().unwrap().clone() {
            Some(error) => Err(error),
            None => Ok("0c9d6f3e-admin".into()),
        })
    }

    fn retire_akadmin<'a>(&'a self, _: &'a Hub, _: &'a Service, admin_uuid: &'a str) -> Answer<'a, ()> {
        if let Some(error) = self.keeps_akadmin.lock().unwrap().clone() {
            return answer(Err(error));
        }
        self.akadmin_replaced_by.lock().unwrap().push(admin_uuid.to_owned());
        let pause = self.pause("retire");
        Box::pin(async move {
            pause.await;
            Ok(())
        })
    }

    fn identify<'a>(&'a self, _: &'a Hub, _: &'a Service, _: &'a str) -> Answer<'a, Identity> {
        answer(Ok(match self.replaced.lock().unwrap().clone() {
            Some(reason) => Identity::Different(reason),
            None => Identity::Same,
        }))
    }

    fn outpost<'a>(&'a self, _: &'a Hub, _: &'a Service) -> Answer<'a, Option<SocketAddrV4>> {
        answer(self.outpost.lock().unwrap().clone())
    }

    fn run<'a>(&'a self, _: &'a Hub, _: &'a Service, script: &'a str) -> Answer<'a, ()> {
        self.scripts.lock().unwrap().push(script.to_owned());
        answer(Ok(()))
    }
}

fn fake(app: &Application) -> Arc<FakeAuthentik> {
    let fake = Arc::new(FakeAuthentik::default());
    app.swap_as(Arc::clone(&fake) as Arc<dyn AuthentikShell>);
    fake
}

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

/// An Authentik, a Grafana and a web domain on one machine. Port 1 on loopback refuses at once,
/// so background deploys and proxy syncs fail fast.
struct Lab {
    server: Server,
    project: Project,
    authentik: Service,
    grafana: Service,
    domain: ServiceDomain,
}

async fn lab() -> laravel::Result<Lab> {
    let server = create!(Server {
        name: "home",
        host: "127.0.0.1",
        port: 1,
        username: "podman",
        public_key: "",
        wg_address: Some("10.213.7.2"),
    })
    .await?;
    let project = create!(Project { name: "Apps" }).await?;
    let authentik = create!(Service {
        project: &project,
        server_id: Some(server.id),
        name: "Authentik",
        app_name: "authentik-abc123",
        compose: "services:\n  server:\n    image: ghcr.io/goauthentik/server:2026.11.0\n    command: server\n    ports: ['${PORT}:9000']\n",
        env: Some("PORT=9000\nROOT_URL=https://auth.example.com/\n"),
    })
    .await?;
    let grafana = create!(Service {
        project: &project,
        server_id: Some(server.id),
        name: "Grafana",
        app_name: "grafana-abc123",
        compose: "services:\n  grafana:\n    image: docker.io/grafana/grafana:13.0.0\n",
        env: Some("ROOT_URL=https://grafana.example.com/\n"),
    })
    .await?;
    let proxy = create!(Proxy { server: &server }).await?;
    let domain = create!(ServiceDomain {
        service_id: Some(grafana.id),
        proxy: &proxy,
        hostname: "grafana.example.com",
        protocol: "http",
        scope: "public",
        port: 3000,
        public_port: 443,
    })
    .await?;

    Ok(Lab {
        server,
        project,
        authentik,
        grafana,
        domain,
    })
}

/// Puts the setup in `state`, as it looks while that lasts.
async fn put_in(authentik: &Service, state: SetupState) -> laravel::Result<()> {
    let mut authentik = authentik.clone();
    update!(authentik { status: "running" }).await?;
    let mut setup = AuthentikSetup::of(&authentik).await?;
    let proven = matches!(state, SetupState::Ready | SetupState::Suspended);
    update!(setup {
        state,
        admin_uuid: proven.then(|| "0c9d6f3e-admin".to_owned()),
        admin_username: proven.then(|| "egor".to_owned()),
        failure: None,
        heartbeat_at: laravel::now(),
    })
    .await
}

/// Links the Grafana and guards its domain as an earlier hub did.
async fn connect_by_hand(lab: &mut Lab) -> laravel::Result<()> {
    let (grafana, domain) = (&mut lab.grafana, &mut lab.domain);
    update!(grafana {
        env: Some("ROOT_URL=https://grafana.example.com/\nSSO_CLIENT_ID=id\nSSO_CLIENT_SECRET=secret\nSSO_URL=https://auth.example.com/\nSSO_SLUG=rizzy-grafana-abc123\n"),
        authentik_id: Some(lab.authentik.id),
    })
    .await?;
    update!(domain {
        authentik_id: Some(lab.authentik.id)
    })
    .await
}

fn admin(username: &str) -> PendingAdmin {
    PendingAdmin {
        username: username.into(),
        name: "Egor".into(),
        email: "egor@example.test".into(),
        password: "long enough one".into(),
    }
}

fn admin_form(username: &str) -> [(&'static str, String); 5] {
    [
        ("name", "Egor".to_owned()),
        ("username", username.to_owned()),
        ("email", "egor@example.test".to_owned()),
        ("password", "long enough one".to_owned()),
        ("password_confirmation", "long enough one".to_owned()),
    ]
}

/// The setup once its background work is over.
async fn settled(authentik: &Service) -> laravel::Result<AuthentikSetup> {
    for _ in 0..50 {
        let setup = AuthentikSetup::of(authentik).await?;
        if !matches!(setup.state, SetupState::CreatingAdmin | SetupState::Verifying) {
            return Ok(setup);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the setup never ended");
}

#[laravel::test]
async fn the_first_deploy_makes_the_admin_and_proves_it(app: Application) -> laravel::Result<()> {
    let authentik_itself = fake(&app);
    let lab = lab().await?;
    let begun = authentik_setup::begin(&lab.authentik, admin("egor")).await?;
    assert_eq!(begun.state, SetupState::Installing);

    let report = authentik::deployed(&hub(&app), &lab.authentik)
        .await?
        .expect("a report");

    assert!(report.contains("egor can sign in and is an admin"), "{report}");
    assert_eq!(authentik_itself.admins(), [("egor".into(), "long enough one".into())]);
    let setup = AuthentikSetup::of(&lab.authentik).await?;
    assert_eq!(setup.state, SetupState::Ready);
    assert_eq!(setup.admin_uuid.as_deref(), Some("0c9d6f3e-admin"));
    assert_eq!(setup.admin_username.as_deref(), Some("egor"));
    assert!(setup.verified_at.is_some());
    assert!(setup.pending_admin.is_none(), "the password is forgotten");
    assert_eq!(
        *authentik_itself.akadmin_replaced_by.lock().unwrap(),
        ["0c9d6f3e-admin"]
    );
    assert!(authentik_setup::ready(&lab.authentik).await?.is_ok());

    authentik::deployed(&hub(&app), &lab.authentik).await?;
    assert_eq!(authentik_itself.admins().len(), 1, "a later deploy makes nobody");

    Ok(())
}

#[laravel::test]
async fn a_setup_that_fails_is_incomplete_and_imports_nothing(app: Application) -> laravel::Result<()> {
    let authentik_itself = fake(&app);
    let mut lab = lab().await?;
    connect_by_hand(&mut lab).await?;
    let mut setup = authentik_setup::begin(&lab.authentik, admin("egor")).await?;

    let failures = [
        ("people", "already has accounts"),
        ("refuses", "the name is taken"),
        ("forgets", "not a superuser"),
        ("akadmin", "akadmin could not be deactivated"),
        ("starts", "first start hasn't finished"),
    ];
    for (failure, reason) in failures {
        *authentik_itself.people.lock().unwrap() = failure == "people";
        *authentik_itself.refuses_admin.lock().unwrap() = (failure == "refuses").then(|| reason.into());
        *authentik_itself.forgets_admin.lock().unwrap() = (failure == "forgets").then(|| reason.into());
        *authentik_itself.keeps_akadmin.lock().unwrap() = (failure == "akadmin").then(|| reason.into());
        *authentik_itself.never_starts.lock().unwrap() = (failure == "starts").then(|| reason.into());
        update!(setup {
            state: SetupState::Installing,
            pending_admin: Some(admin("egor")),
        })
        .await?;

        let report = authentik::deployed(&hub(&app), &lab.authentik)
            .await?
            .expect("a report");

        setup.refresh().await?;
        assert_eq!(setup.state, SetupState::Incomplete, "{failure}");
        assert!(
            setup.failure.as_deref().unwrap_or_default().contains(reason),
            "{failure}"
        );
        assert!(setup.pending_admin.is_none(), "{failure}: the password is forgotten");
        assert!(setup.admin_uuid.is_none(), "{failure}");
        assert!(
            report.contains("What is connected already was kept as it was"),
            "{report}"
        );
        assert!(
            authentik_itself.scripts().is_empty(),
            "{failure}: something was imported"
        );
        assert!(
            authentik_itself.akadmin_replaced_by.lock().unwrap().is_empty(),
            "{failure}: akadmin stays until the admin is proven"
        );
    }

    Ok(())
}

#[laravel::test]
async fn a_failed_first_deploy_ends_the_setup_as_incomplete(app: Application) -> laravel::Result<()> {
    let authentik_itself = fake(&app);
    let lab = lab().await?;
    authentik_setup::begin(&lab.authentik, admin("egor")).await?;
    create!(Deployment {
        service: &lab.authentik,
        action: "deploy",
        status: "failed",
    })
    .await?;

    authentik::deployed(&hub(&app), &lab.authentik).await?;

    let setup = AuthentikSetup::of(&lab.authentik).await?;
    assert_eq!(setup.state, SetupState::Incomplete);
    assert!(setup.pending_admin.is_none());
    assert!(
        authentik_itself.admins().is_empty(),
        "only finishing the setup makes the admin now"
    );

    Ok(())
}

#[laravel::test]
async fn a_setup_the_hub_stopped_in_the_middle_of_is_incomplete(app: Application) -> laravel::Result<()> {
    let _authentik_itself = fake(&app);
    let lab = lab().await?;

    for state in [SetupState::CreatingAdmin, SetupState::Verifying] {
        put_in(&lab.authentik, state).await?;
        assert_eq!(
            authentik_setup::settle(&lab.authentik).await?.state,
            state,
            "still running"
        );

        app.travel(3.minutes());
        assert_eq!(
            authentik_setup::settle(&lab.authentik).await?.state,
            SetupState::Incomplete
        );
        app.travel_back();
    }

    Ok(())
}

#[laravel::test]
async fn an_app_can_only_be_linked_to_a_ready_authentik(app: Application) -> laravel::Result<()> {
    let _authentik_itself = fake(&app);
    let session = unlocked(&app).await?;
    let lab = lab().await?;
    let path = format!("/services/{}", lab.grafana.uuid);
    let link = async || {
        app.post(format!("{path}/sign-in"))
            .with_cookies_from(&session)
            .from(&path)
            .form([("authentik", lab.authentik.uuid.to_string())])
            .await
    };

    for state in NOT_READY {
        put_in(&lab.authentik, state).await?;
        link().await.assert_redirect_back_with_errors(&["authentik"]);
        let grafana = Service::find_or_fail(lab.grafana.id).await?;
        assert_eq!(grafana.authentik_id, None, "{state:?}");
        assert!(!grafana.variables().contains_key("SSO_CLIENT_ID"), "{state:?}");
    }
    app.assert_database_count("deployments", 0).await;

    put_in(&lab.authentik, SetupState::Ready).await?;
    link().await.assert_redirect_to(&path);
    let grafana = Service::find_or_fail(lab.grafana.id).await?;
    assert_eq!(grafana.authentik_id, Some(lab.authentik.id));

    Ok(())
}

#[laravel::test]
async fn a_new_app_is_only_linked_to_a_ready_authentik(app: Application) -> laravel::Result<()> {
    let _authentik_itself = fake(&app);
    let session = unlocked(&app).await?;
    let lab = lab().await?;
    let install = async || {
        app.post("/apps/grafana/installs")
            .with_cookies_from(&session)
            .form([("server", lab.server.uuid.to_string())])
            .await
            .assert_redirect();
        Service::query()
            .order_by(Service::id.desc())
            .first()
            .await
            .map(|installed| installed.expect("installed"))
    };

    for state in NOT_READY {
        put_in(&lab.authentik, state).await?;
        assert!(matches!(authentik::default_for(lab.project.id).await?, Some(Err(_))));
        let grafana = install().await?;
        assert_eq!(grafana.authentik_id, None, "{state:?}");
        assert!(!grafana.variables().contains_key("SSO_CLIENT_ID"), "{state:?}");
    }

    put_in(&lab.authentik, SetupState::Ready).await?;
    assert_eq!(install().await?.authentik_id, Some(lab.authentik.id));

    Ok(())
}

#[laravel::test]
async fn a_domain_can_only_be_guarded_by_a_ready_authentik(app: Application) -> laravel::Result<()> {
    let _authentik_itself = fake(&app);
    let session = unlocked(&app).await?;
    let lab = lab().await?;
    let path = format!("/services/{}", lab.grafana.uuid);
    let guard = async || {
        app.put(format!("/service-domains/{}/guard", lab.domain.uuid))
            .with_cookies_from(&session)
            .from(&path)
            .form([("authentik", lab.authentik.uuid.to_string())])
            .await
    };

    for state in NOT_READY {
        put_in(&lab.authentik, state).await?;
        guard().await.assert_redirect_back_with_errors(&["authentik"]);
        let domain = ServiceDomain::find_or_fail(lab.domain.id).await?;
        assert_eq!(domain.authentik_id, None, "{state:?}");
    }

    put_in(&lab.authentik, SetupState::Ready).await?;
    guard().await.assert_redirect_to(&path);
    let domain = ServiceDomain::find_or_fail(lab.domain.id).await?;
    assert_eq!(domain.authentik_id, Some(lab.authentik.id));

    Ok(())
}

#[laravel::test]
async fn deploys_push_sign_ins_into_a_ready_authentik_only(app: Application) -> laravel::Result<()> {
    let authentik_itself = fake(&app);
    let mut lab = lab().await?;
    connect_by_hand(&mut lab).await?;
    let hub = hub(&app);

    // Installing is left out: deploying Authentik is what ends it...
    for state in NOT_READY.into_iter().filter(|state| *state != SetupState::Installing) {
        put_in(&lab.authentik, state).await?;
        *authentik_itself.replaced.lock().unwrap() = Some("another database".into());

        let report = authentik::deployed(&hub, &lab.grafana).await?.expect("a report");
        assert!(report.contains("kept as it was"), "{state:?}: {report}");
        authentik::deployed(&hub, &lab.authentik).await?;

        assert!(authentik_itself.scripts().is_empty(), "{state:?}");
        let grafana = Service::find_or_fail(lab.grafana.id).await?;
        assert_eq!(grafana.authentik_id, Some(lab.authentik.id), "{state:?}: still linked");
        assert_eq!(grafana.variables()["SSO_CLIENT_ID"], "id", "{state:?}: still linked");
        let domain = ServiceDomain::find_or_fail(lab.domain.id).await?;
        assert_eq!(domain.authentik_id, Some(lab.authentik.id), "{state:?}: still guarded");
    }

    *authentik_itself.replaced.lock().unwrap() = None;
    put_in(&lab.authentik, SetupState::Ready).await?;
    authentik::deployed(&hub, &lab.grafana).await?;
    assert_eq!(authentik_itself.scripts().len(), 1, "the app's own provider");
    authentik::deployed(&hub, &lab.authentik).await?;
    assert_eq!(authentik_itself.scripts().len(), 3, "and the app and its domain again");

    Ok(())
}

#[laravel::test]
async fn an_authentik_that_was_replaced_is_suspended_until_it_is_back(app: Application) -> laravel::Result<()> {
    let authentik_itself = fake(&app);
    let mut lab = lab().await?;
    connect_by_hand(&mut lab).await?;
    put_in(&lab.authentik, SetupState::Ready).await?;
    let hub = hub(&app);
    let ready = authentik_setup::ready(&lab.authentik).await?.expect("ready");

    *authentik_itself.replaced.lock().unwrap() = Some("its admin is gone".into());
    let error = authentik::sync_guard(&hub, &lab.domain, &ready).await.unwrap_err();

    assert!(error.contains("its admin is gone"), "{error}");
    assert!(authentik_itself.scripts().is_empty());
    let setup = AuthentikSetup::of(&lab.authentik).await?;
    assert_eq!(setup.state, SetupState::Suspended);
    assert_eq!(setup.failure.as_deref(), Some("its admin is gone"));

    *authentik_itself.replaced.lock().unwrap() = None;
    assert!(
        authentik::sync_client(&hub, &lab.grafana, &ready).await.is_err(),
        "a proof from before the suspension is worthless"
    );
    authentik::deployed(&hub, &lab.authentik).await?;
    assert_eq!(AuthentikSetup::of(&lab.authentik).await?.state, SetupState::Ready);

    Ok(())
}

#[laravel::test]
async fn a_legacy_setup_can_be_finished_only_while_nobody_uses_it(app: Application) -> laravel::Result<()> {
    let authentik_itself = fake(&app);
    let session = unlocked(&app).await?;
    let lab = lab().await?;
    let path = format!("/sso/{}", lab.authentik.uuid);
    let finish = async |username: &str| {
        app.put(&path)
            .with_cookies_from(&session)
            .from("/sso")
            .form(admin_form(username))
            .await
    };

    *authentik_itself.people.lock().unwrap() = true;
    let page = app.get("/sso").with_cookies_from(&session).await;
    page.assert_inertia()
        .equals("providers.0.setup.state", "incomplete")
        .load_deferred_props()
        .await
        .equals(&format!("next_steps.{}.step", lab.authentik.uuid), "start_over");
    finish("egor").await.assert_redirect_to("/sso");
    let setup = settled(&lab.authentik).await?;
    assert_eq!(setup.state, SetupState::Incomplete);
    assert!(authentik_itself.admins().is_empty());

    *authentik_itself.people.lock().unwrap() = false;
    app.get("/sso")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .load_deferred_props()
        .await
        .equals(&format!("next_steps.{}.step", lab.authentik.uuid), "finish");
    finish("akadmin").await.assert_redirect_back_with_errors(&["username"]);
    finish("egor").await.assert_redirect_to("/sso");
    assert_eq!(settled(&lab.authentik).await?.state, SetupState::Ready);
    assert_eq!(authentik_itself.admins().len(), 1);

    finish("other").await.assert_redirect_to("/sso");
    let setup = settled(&lab.authentik).await?;
    assert_eq!(setup.admin_username.as_deref(), Some("egor"));
    assert_eq!(
        authentik_itself.admins().len(),
        1,
        "a ready Authentik gets no second admin"
    );

    Ok(())
}

#[laravel::test]
async fn guards_of_look_alike_hostnames_stay_apart(app: Application) -> laravel::Result<()> {
    let authentik_itself = fake(&app);
    let lab = lab().await?;
    put_in(&lab.authentik, SetupState::Ready).await?;
    // Both were guarded by an earlier hub, which gave them one provider.
    let mut guarded = Vec::new();
    for hostname in ["a-b.example.com", "a.b.example.com"] {
        guarded.push(
            create!(ServiceDomain {
                service_id: Some(lab.grafana.id),
                proxy_id: lab.domain.proxy_id,
                hostname,
                protocol: "http",
                scope: "public",
                port: 3000,
                public_port: 443,
                authentik_id: Some(lab.authentik.id),
                guarded: true,
            })
            .await?,
        );
    }
    let old = "rizzy-a-b-example-com";
    assert!(guarded.iter().all(|domain| authentik::slug_of_guard(domain) == old));

    authentik::deployed(&hub(&app), &lab.authentik).await?;

    for domain in &mut guarded {
        domain.refresh().await?;
    }
    let slugs: Vec<String> = guarded.iter().map(authentik::slug_of_guard).collect();
    assert_ne!(slugs[0], slugs[1]);
    assert!(
        slugs.contains(&old.to_owned()),
        "one of them keeps the provider there is"
    );
    for (domain, slug) in guarded.iter().zip(&slugs) {
        let script = authentik_itself
            .scripts()
            .into_iter()
            .find(|script| script.contains(&format!("https://{}", domain.hostname)))
            .expect("its own provider");
        assert!(script.contains(slug));
    }

    let pushed = authentik_itself.scripts().len();
    authentik::forget_guard(&hub(&app), &slugs[0], &lab.authentik)
        .await
        .unwrap();
    assert_eq!(authentik_itself.scripts().len(), pushed, "a guard in use stays");
    let first = &mut guarded[0];
    update!(first { authentik_id: None }).await?;
    authentik::forget_guard(&hub(&app), &slugs[0], &lab.authentik)
        .await
        .unwrap();
    let removal = authentik_itself.scripts().pop().expect("a removal");
    assert!(removal.contains("absent") && removal.contains(&slugs[0]));
    assert!(!removal.contains(&format!("\\\"{}\\\"", slugs[1])));

    Ok(())
}

/// What was run inside Authentik once `count` scripts were, from background work.
async fn scripts_after(authentik_itself: &FakeAuthentik, count: usize) -> Vec<String> {
    for _ in 0..50 {
        if authentik_itself.scripts().len() >= count {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    authentik_itself.scripts()
}

#[laravel::test]
async fn removing_a_guarded_domain_removes_its_guard_from_authentik(app: Application) -> laravel::Result<()> {
    let authentik_itself = fake(&app);
    let session = unlocked(&app).await?;
    let mut lab = lab().await?;
    connect_by_hand(&mut lab).await?;

    app.delete(format!("/service-domains/{}", lab.domain.uuid))
        .with_cookies_from(&session)
        .from("/")
        .await
        .assert_redirect();

    app.assert_model_missing(&lab.domain).await;
    let scripts = scripts_after(&authentik_itself, 1).await;
    assert_eq!(scripts.len(), 1);
    assert!(scripts[0].contains("proxyprovider") && scripts[0].contains("absent"));
    assert!(scripts[0].contains("rizzy-grafana-example-com"));

    Ok(())
}

#[laravel::test]
async fn removing_a_linked_app_removes_it_and_its_guards_from_authentik(app: Application) -> laravel::Result<()> {
    let authentik_itself = fake(&app);
    let session = unlocked(&app).await?;
    let mut lab = lab().await?;
    connect_by_hand(&mut lab).await?;

    app.delete(format!("/services/{}", lab.grafana.uuid))
        .with_cookies_from(&session)
        .form([("forget", "1")])
        .await
        .assert_redirect();

    app.assert_model_missing(&lab.grafana).await;
    let scripts = scripts_after(&authentik_itself, 2).await;
    assert_eq!(scripts.len(), 2);
    assert!(scripts.iter().all(|script| script.contains("absent")));
    assert!(
        scripts
            .iter()
            .any(|script| script.contains("oauth2provider") && script.contains("rizzy-grafana-abc123"))
    );
    assert!(
        scripts
            .iter()
            .any(|script| script.contains("proxyprovider") && script.contains("rizzy-grafana-example-com"))
    );

    Ok(())
}

#[laravel::test]
async fn an_app_linked_again_is_not_forgotten_by_the_earlier_disconnect(app: Application) -> laravel::Result<()> {
    let authentik_itself = fake(&app);
    let mut lab = lab().await?;
    put_in(&lab.authentik, SetupState::Ready).await?;
    let hub = hub(&app);
    let ready = authentik_setup::ready(&lab.authentik).await?.expect("ready");
    let grafana = &mut lab.grafana;
    update!(grafana {
        env: Some(
            "BIND_IP=10.213.7.2\nPORT=3000\nLOKI_PORT=3100\nADMIN_PASSWORD=x\nROOT_URL=https://grafana.example.com/\n"
        ),
    })
    .await?;
    authentik::link(&mut lab.grafana, &ready).await.unwrap();
    let before = lab.grafana.clone();
    let slug = before.variables()["SSO_SLUG"].clone();

    authentik::unlink(&mut lab.grafana).await?;
    assert!(
        authentik::sync_client(&hub, &before, &ready).await.is_err(),
        "a push from before the disconnect comes too late"
    );
    assert!(authentik_itself.scripts().is_empty());

    authentik::link(&mut lab.grafana, &ready).await.unwrap();
    assert_eq!(lab.grafana.variables()["SSO_SLUG"], slug, "the same name in Authentik");
    authentik::forget_client(&hub, &before, Some(&lab.authentik), &slug)
        .await
        .unwrap();
    assert!(authentik_itself.scripts().is_empty(), "it is in use again");
    authentik::sync_client(&hub, &before, &ready).await.unwrap();
    let pushed = authentik_itself.scripts().pop().expect("a push");
    assert!(
        pushed.contains(&lab.grafana.variables()["SSO_CLIENT_SECRET"]),
        "with the credentials of the new link"
    );

    authentik::unlink(&mut lab.grafana).await?;
    authentik::forget_client(&hub, &lab.grafana, Some(&lab.authentik), &slug)
        .await
        .unwrap();
    assert!(authentik_itself.scripts().pop().expect("a removal").contains("absent"));

    Ok(())
}

#[laravel::test]
async fn nothing_is_connected_to_an_authentik_that_is_being_removed(app: Application) -> laravel::Result<()> {
    let _authentik_itself = fake(&app);
    let session = unlocked(&app).await?;
    let mut lab = lab().await?;
    put_in(&lab.authentik, SetupState::Ready).await?;
    let mut removal = create!(Deployment {
        service: &lab.authentik,
        action: "remove",
        status: "running",
        heartbeat_at: laravel::now(),
    })
    .await?;
    let path = format!("/services/{}", lab.grafana.uuid);

    app.post(format!("{path}/sign-in"))
        .with_cookies_from(&session)
        .from(&path)
        .form([("authentik", lab.authentik.uuid.to_string())])
        .await
        .assert_redirect_back_with_errors(&["authentik"]);
    app.put(format!("/service-domains/{}/guard", lab.domain.uuid))
        .with_cookies_from(&session)
        .from(&path)
        .form([("authentik", lab.authentik.uuid.to_string())])
        .await
        .assert_redirect_back_with_errors(&["authentik"]);
    assert!(matches!(authentik::default_for(lab.project.id).await?, Some(Err(_))));

    // One that got connected at the last moment stops the removal...
    connect_by_hand(&mut lab).await?;
    update!(removal { status: "queued" }).await?;
    deploys::running(removal.id, Action::Remove { volumes: true }, hub(&app)).await?;
    removal.refresh().await?;
    assert_eq!(removal.status, "failed");
    let log = removal.log.unwrap_or_default();
    assert!(log.contains("still the sign-in for Grafana"), "{log}");
    app.assert_model_exists(&lab.authentik).await;

    Ok(())
}

#[laravel::test]
async fn an_app_whose_authentik_is_gone_can_still_be_disconnected(app: Application) -> laravel::Result<()> {
    let authentik_itself = fake(&app);
    let session = unlocked(&app).await?;
    let mut lab = lab().await?;
    connect_by_hand(&mut lab).await?;
    lab.authentik.delete().await?;
    let path = format!("/services/{}", lab.grafana.uuid);

    app.get("/sso")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals("clients.0.stranded", true);
    app.delete(format!("{path}/sign-in"))
        .with_cookies_from(&session)
        .from(&path)
        .await
        .assert_redirect_to(&path);

    let grafana = Service::find_or_fail(lab.grafana.id).await?;
    assert!(!grafana.variables().keys().any(|key| key.starts_with("SSO_")));
    assert_eq!(grafana.variables()["ROOT_URL"], "https://grafana.example.com/");
    app.assert_database_count("deployments", 1).await;
    assert!(authentik_itself.scripts().is_empty());

    Ok(())
}

#[laravel::test]
async fn an_install_the_hub_stopped_in_the_middle_of_is_incomplete(app: Application) -> laravel::Result<()> {
    let _authentik_itself = fake(&app);
    let lab = lab().await?;
    let mut setup = authentik_setup::begin(&lab.authentik, admin("egor")).await?;
    let state = async || authentik_setup::settle(&lab.authentik).await.map(|setup| setup.state);

    app.travel(9.minutes());
    assert_eq!(state().await?, SetupState::Installing, "still at DNS and the proxies");
    app.travel(11.minutes());
    assert_eq!(state().await?, SetupState::Incomplete, "it never got to a deploy");
    app.travel_back();

    setup.refresh().await?;
    update!(setup {
        state: SetupState::Installing,
        pending_admin: Some(admin("egor")),
    })
    .await?;
    let mut deployment = create!(Deployment {
        service: &lab.authentik,
        action: "deploy",
        status: "running",
        runner: "web-gone/1",
        heartbeat_at: laravel::now(),
    })
    .await?;
    assert_eq!(state().await?, SetupState::Installing);
    update!(deployment { status: "succeeded" }).await?;
    assert_eq!(state().await?, SetupState::Installing, "the deploy hook is at work");

    app.travel(3.minutes());
    assert_eq!(state().await?, SetupState::Incomplete);
    setup.refresh().await?;
    assert!(setup.pending_admin.is_none(), "the password is forgotten");
    assert!(setup.failure.unwrap_or_default().contains("restarted"));

    Ok(())
}

#[laravel::test]
async fn an_admin_password_typed_for_an_earlier_hub_is_forgotten(app: Application) -> laravel::Result<()> {
    let _authentik_itself = fake(&app);
    let session = unlocked(&app).await?;
    let mut lab = lab().await?;
    let authentik = &mut lab.authentik;
    let old = "PORT=9000\nFIRST_ADMIN_USERNAME=egor\nFIRST_ADMIN_PASSWORD=typed long ago\nROOT_URL=https://auth.example.com/\n";
    let kept = "PORT=9000\nROOT_URL=https://auth.example.com/\n";

    for path in ["/sso".to_owned(), format!("/services/{}", authentik.uuid)] {
        update!(authentik { env: Some(old) }).await?;

        app.get(&path)
            .with_cookies_from(&session)
            .await
            .assert_ok()
            .assert_dont_see("typed long ago");

        authentik.refresh().await?;
        assert_eq!(authentik.env.as_deref().map(String::as_str), Some(kept), "{path}");
    }

    Ok(())
}

/// Whether the proxy asks Authentik about the lab's domain; closed otherwise.
async fn is_asked(lab: &Lab) -> laravel::Result<bool> {
    let proxy = Proxy::find_or_fail(lab.domain.proxy_id).await?;
    let config = proxies::config(&proxy, &lab.server)
        .await?
        .expect("a config")
        .dynamic_config();
    let asked = config.contains(&format!("http://{OUTPOST}/outpost.goauthentik.io/auth/traefik"));
    assert_ne!(asked, config.contains("servers: []"), "{config}");
    assert_eq!(asked, config.contains("http://10.213.7.2:3000"), "{config}");

    Ok(asked)
}

#[laravel::test]
async fn proxies_only_ask_where_authentik_was_seen(app: Application) -> laravel::Result<()> {
    let authentik_itself = fake(&app);
    let mut lab = lab().await?;
    connect_by_hand(&mut lab).await?;
    put_in(&lab.authentik, SetupState::Ready).await?;
    let mut proxy = Proxy::find_or_fail(lab.domain.proxy_id).await?;
    let hub = hub(&app);
    assert!(!is_asked(&lab).await?, "nobody looked yet");

    // The push itself fails: port 1 takes no config...
    let _ = proxies::sync(&hub, &mut proxy).await?;
    assert!(is_asked(&lab).await?);

    *authentik_itself.outpost.lock().unwrap() = Err("the machine is off".into());
    let _ = proxies::sync(&hub, &mut proxy).await?;
    assert!(is_asked(&lab).await?, "not being able to look changes nothing");

    *authentik_itself.outpost.lock().unwrap() = Ok(None);
    let authentik = &mut lab.authentik;
    update!(authentik { status: "deploying" }).await?;
    let _ = proxies::sync(&hub, &mut proxy).await?;
    assert!(is_asked(&lab).await?, "the deploy looks once it is done");
    let authentik = &mut lab.authentik;
    update!(authentik { status: "running" }).await?;
    let _ = proxies::sync(&hub, &mut proxy).await?;
    assert!(!is_asked(&lab).await?, "something else is there");

    *authentik_itself.outpost.lock().unwrap() = Ok(Some(OUTPOST));
    authentik::deployed(&hub, &lab.authentik).await?;
    assert!(is_asked(&lab).await?, "a deploy brought it back");

    Ok(())
}

/// Runs one operation to its end and answers with its status and log.
async fn operation(app: &Application, service: &Service, action: Action) -> laravel::Result<(String, String)> {
    let mut deployment = create!(Deployment {
        service: service,
        action: if action == Action::Stop { "stop" } else { "deploy" },
        status: "queued",
    })
    .await?;
    deploys::running(deployment.id, action, hub(app)).await?;
    deployment.refresh().await?;

    Ok((deployment.status, deployment.log.unwrap_or_default()))
}

#[laravel::test]
async fn nothing_else_gets_the_address_proxies_ask_authentik_at(app: Application) -> laravel::Result<()> {
    let _authentik_itself = fake(&app);
    let mut lab = lab().await?;
    connect_by_hand(&mut lab).await?;
    put_in(&lab.authentik, SetupState::Ready).await?;
    guards::verify(&hub(&app), &lab.authentik).await?;
    let mut other = create!(Service {
        project: &lab.project,
        server_id: Some(lab.server.id),
        name: "Other",
        app_name: "other-abc123",
        compose: "services:\n  web:\n    image: docker.io/library/nginx:1.27\n    ports: ['9000:80']\n",
    })
    .await?;

    let (status, log) = operation(&app, &other, Action::Deploy).await?;
    assert_eq!(status, "failed");
    assert!(log.contains("where the proxies ask Authentik"), "{log}");
    update!(other {
        compose: "services:\n  web:\n    image: docker.io/library/nginx:1.27\n    ports: ['8080:80']\n",
    })
    .await?;
    let (_, log) = operation(&app, &other, Action::Deploy).await?;
    assert!(!log.contains("where the proxies ask"), "{log}");
    assert!(is_asked(&lab).await?);

    // The same Authentik again needs no closing; stopping it leaves its port to anyone.
    let (_, log) = operation(&app, &lab.authentik, Action::Deploy).await?;
    assert!(!log.contains("told to close"), "{log}");
    assert!(is_asked(&lab).await?);
    let (status, log) = operation(&app, &lab.authentik, Action::Stop).await?;
    assert_eq!(status, "failed", "the proxy can't be told");
    assert!(log.contains("couldn't be told to close them first"), "{log}");
    assert!(!is_asked(&lab).await?);

    Ok(())
}

/// The hub was restored from a backup made while the setup still ran.
#[laravel::test]
async fn a_completed_setup_is_taken_over_again_without_touching_authentik(app: Application) -> laravel::Result<()> {
    let authentik_itself = fake(&app);
    let session = unlocked(&app).await?;
    let lab = lab().await?;
    let completed = Completion::By(ProvenAdmin {
        uuid: "0c9d6f3e-admin".into(),
        username: "egor".into(),
    });
    let mut setup = AuthentikSetup::of(&lab.authentik).await?;
    let mut begin_again = async || {
        setup.refresh().await?;
        update!(setup {
            attempt: uuid7(),
            state: SetupState::Incomplete,
            admin_uuid: None,
        })
        .await
    };
    let taken_back = async || {
        let setup = settled(&lab.authentik).await?;
        assert_eq!(setup.state, SetupState::Ready);
        assert_eq!(setup.admin_uuid.as_deref(), Some("0c9d6f3e-admin"));
        assert_eq!(setup.admin_username.as_deref(), Some("egor"));
        assert!(setup.pending_admin.is_none());
        assert!(authentik_itself.admins().is_empty(), "no password or group is changed");
        laravel::Result::Ok(())
    };

    *authentik_itself.completed.lock().unwrap() = completed.clone();
    app.put(format!("/sso/{}", lab.authentik.uuid))
        .with_cookies_from(&session)
        .from("/sso")
        .form(admin_form("intruder"))
        .await
        .assert_redirect_to("/sso");
    taken_back().await?;

    begin_again().await?;
    let step = authentik_setup::next_step(&hub(&app), &lab.authentik).await?;
    assert_eq!(step, NextStep::Done);
    taken_back().await?;

    begin_again().await?;
    let report = authentik::deployed(&hub(&app), &lab.authentik)
        .await?
        .expect("a report");
    assert!(report.contains("egor is still its admin"), "{report}");
    taken_back().await?;

    // Its admin is gone: nobody can be proven, and nobody new is made.
    begin_again().await?;
    *authentik_itself.completed.lock().unwrap() = Completion::Lost;
    let step = authentik_setup::next_step(&hub(&app), &lab.authentik).await?;
    assert_eq!(step, NextStep::StartOver);
    authentik_setup::finish(&hub(&app), &lab.authentik, admin("intruder"))
        .await?
        .unwrap();
    let setup = settled(&lab.authentik).await?;
    assert_eq!(setup.state, SetupState::Incomplete);
    assert!(authentik_itself.admins().is_empty());

    Ok(())
}

#[laravel::test]
async fn an_attempt_that_was_overtaken_leaves_its_successor_alone(app: Application) -> laravel::Result<()> {
    let authentik_itself = fake(&app);
    let lab = lab().await?;

    // The successor takes over while the first attempt makes the admin, or right before its end.
    for (at, overtaken_by) in [
        ("create", SetupState::CreatingAdmin),
        ("create", SetupState::Ready),
        ("retire", SetupState::Verifying),
        ("retire", SetupState::Ready),
    ] {
        let mut setup = AuthentikSetup::of(&lab.authentik).await?;
        update!(setup {
            attempt: uuid7(),
            state: SetupState::Installing,
            pending_admin: Some(admin("first")),
            admin_uuid: None,
            runner: None,
        })
        .await?;
        let successor = uuid7();
        *authentik_itself.pauses_at.lock().unwrap() = Some((at, Arc::new(tokio::sync::Barrier::new(2))));
        let pause = authentik_itself.pauses_at.lock().unwrap().clone().expect("a pause").1;
        let first = {
            let (hub, authentik) = (hub(&app), lab.authentik.clone());
            laravel::task::spawn(async move { authentik_setup::deployed(&hub, &authentik).await })
        };

        pause.wait().await;
        update!(setup {
            attempt: successor,
            state: overtaken_by,
            pending_admin: Some(admin("second")),
            admin_uuid: Some("second-admin"),
            runner: Some("web-other/1"),
        })
        .await?;
        pause.wait().await;
        let report = first.await??.expect("a report");

        assert!(report.contains("given up"), "{report}");
        setup.refresh().await?;
        assert_eq!(setup.attempt, successor);
        assert_eq!(setup.state, overtaken_by, "overtaken at {at}");
        assert_eq!(setup.admin_uuid.as_deref(), Some("second-admin"));
        assert_eq!(setup.runner.as_deref(), Some("web-other/1"));
        let pending = setup.pending_admin.as_deref().map(|admin| admin.username.clone());
        assert_eq!(pending.as_deref(), Some("second"), "its password is still needed");
    }

    Ok(())
}
