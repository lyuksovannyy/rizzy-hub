//! Sets up a real Authentik the way the hub does, and connects a real Forgejo to it. Needs
//! rootless Podman, curl, about 2 GB of memory and a few minutes, so it only runs on request:
//! `RUST_MIN_STACK=8388608 cargo test --test authentik_podman -- --ignored --nocapture` (unoptimized,
//! it outgrows a test thread's stack). Everything it starts is
//! called `rizzy-probe-ak-…`, listens on loopback only and is removed again;
//! `RIZZY_TEST_KEEP=1` leaves it running to look at.

use std::process::Command;
use std::time::Duration;

use app::config::hub::Hub;
use app::models::{
    AuthentikSetup, Deployment, PendingAdmin, Project, Proxy, Server, Service, ServiceDomain, SetupState, SsoIdentity,
    SsoProvider, User,
};
use app::support::authentik_shell::{Completion, Identity, ProvenAdmin, script, shell};
use app::support::deploys::{self, Action};
use app::support::sso_wiring::{self, Connection, State};
use app::support::{authentik, authentik_setup};
use laravel::model::{create, update};
use laravel::str::{Uuid, uuid7};
use laravel::testing::prelude::*;
use serde_json::json;

const AUTHENTIK: &str = "rizzy-probe-ak";
const FORGEJO: &str = "rizzy-probe-ak-git";
const PASSWORD: &str = "a \"quoted\" p$ss'wörd\\";

fn podman(args: &[&str]) -> String {
    let output = Command::new("podman").args(args).output().expect("podman runs");
    String::from_utf8_lossy(&output.stdout).into_owned() + &String::from_utf8_lossy(&output.stderr)
}

fn clean_up() {
    for stack in [FORGEJO, AUTHENTIK] {
        for id in podman(&["ps", "-aq", "--filter", &format!("name=^{stack}-")]).lines() {
            podman(&["rm", "--force", "--time", "2", id]);
        }
        for volume in podman(&["volume", "ls", "-q", "--filter", &format!("name=^{stack}")]).lines() {
            podman(&["volume", "rm", "--force", volume]);
        }
        for network in podman(&["network", "ls", "-q", "--filter", &format!("name=^{stack}")]).lines() {
            podman(&["network", "rm", "--force", network]);
        }
    }
}

struct Leftovers;

impl Drop for Leftovers {
    fn drop(&mut self) {
        if std::env::var_os("RIZZY_TEST_KEEP").is_none() {
            clean_up();
        }
    }
}

/// A catalog app on this machine, from a registry that doesn't limit pulls.
async fn service(project: &Project, app_name: &str, compose: &str, env: String) -> laravel::Result<Service> {
    create!(Service {
        project: project,
        name: app_name,
        app_name,
        compose: compose.replace("docker.io/library/", "mirror.gcr.io/library/"),
        env: Some(env),
    })
    .await
}

/// Deploys, with everything that follows a deploy, and answers with the log.
async fn deploy(hub: &Hub, service: &Service) -> laravel::Result<String> {
    let mut deployment = create!(Deployment {
        service: service,
        action: "deploy",
        status: "queued",
    })
    .await?;
    deploys::running(deployment.id, Action::Deploy, hub.clone()).await?;
    deployment.refresh().await?;
    let log = deployment.log.unwrap_or_default();
    println!("--- {}\n{log}", service.name);
    assert_eq!(deployment.status, "succeeded");

    Ok(log)
}

async fn setting_up(authentik: &Service) -> laravel::Result<bool> {
    let state = AuthentikSetup::of(authentik).await?.state;
    Ok(matches!(state, SetupState::CreatingAdmin | SetupState::Verifying))
}

/// Where Forgejo sends someone who picks its Authentik sign-in.
async fn forgejo_redirect() -> String {
    for _ in 0..40 {
        let output = Command::new("curl")
            .args(["-s", "-o", "/dev/null", "-w", "%{redirect_url}"])
            .arg("http://127.0.0.1:19015/user/oauth2/authentik")
            .output()
            .expect("curl runs");
        let url = String::from_utf8_lossy(&output.stdout).into_owned();
        if url.contains("client_id=") {
            return url;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    panic!("Forgejo never offered the sign-in");
}

/// Lets Forgejo's container open Authentik at the loopback address this machine uses, from
/// its first second on and again after a restart.
fn let_forgejo_reach_authentik() {
    std::thread::spawn(|| {
        let container = format!("{FORGEJO}-forgejo");
        loop {
            podman(&["network", "connect", AUTHENTIK, &container]);
            podman(&[
                "exec",
                "--detach",
                &container,
                "nc",
                "-lk",
                "-p",
                "19014",
                "-e",
                "nc",
                &format!("{AUTHENTIK}-server"),
                "9000",
            ]);
            std::thread::sleep(Duration::from_millis(300));
        }
    });
}

/// Asks Authentik itself.
async fn check(hub: &Hub, service: &Service, condition: &str) {
    let script = script(
        &format!(
            "from authentik.core.models import *\nfrom authentik.outposts.models import Outpost\nif not ({condition}):\n    refuse('not so')"
        ),
        &json!({ "password": PASSWORD }),
    );
    let answer = shell().await.unwrap().run(hub, service, &script).await;
    assert!(answer.is_ok(), "{condition}: {answer:?}");
}

/// An application from before groups stays open until somebody asks for the limit; a new one never
/// is.
async fn only_what_was_open_stays_open(hub: &Hub, authentik: &Service, admin: &str) {
    let put_in = async |slug: &str, access: bool, limit: bool| {
        let script = script(
            include_str!("../resources/authentik/apply.py"),
            &json!({
                "admin": admin,
                "access": access.then_some(slug),
                "limit": limit,
                "forget": null,
                "outpost": null,
                "blueprint": format!("version: 1\nmetadata: {{name: {slug}}}\nentries:\n  - model: authentik_core.application\n    identifiers: {{slug: {slug}}}\n    attrs: {{name: {slug}}}\n"),
            }),
        );
        shell().await.unwrap().apply(hub, authentik, &script).await.unwrap()
    };
    assert_eq!(put_in("older", false, false).await, None);
    assert_eq!(put_in("older", true, false).await, None);
    check(hub, authentik, "not Group.objects.filter(name='older').exists()").await;
    let group = put_in("older", true, true).await;
    assert!(group.is_some());
    assert_eq!(put_in("older", true, false).await, group, "it stays limited");
    assert!(put_in("newer", true, false).await.is_some());
}

/// Whether Authentik lets this account into an application, by its own rules.
async fn lets_in(hub: &Hub, service: &Service, slug: &str, username: &str, expected: bool) {
    let script = script(
        "from authentik.core.models import Application, User\n\
         from authentik.policies.engine import PolicyEngine\n\
         engine = PolicyEngine(Application.objects.get(slug=ARGS['slug']), User.objects.get(username=ARGS['username']))\n\
         engine.use_cache = False\n\
         engine.build()\n\
         if engine.passing != ARGS['expected']:\n    refuse('not so')",
        &json!({ "slug": slug, "username": username, "expected": expected }),
    );
    let answer = shell().await.unwrap().run(hub, service, &script).await;
    assert!(answer.is_ok(), "{username} at {slug} should be {expected}: {answer:?}");
}

/// The hub's own line, once nothing is being wired any more.
async fn wired_panel() -> laravel::Result<Connection> {
    loop {
        let lines = sso_wiring::connections().await?;
        if !sso_wiring::is_running(&lines).await? {
            return Ok(lines.into_iter().next().expect("the panel is first"));
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

#[laravel::test(app = app::testing::with_real_podman)]
#[ignore]
async fn a_real_authentik_is_set_up_and_connected(app: Application) -> laravel::Result<()> {
    clean_up();
    let _leftovers = Leftovers;
    let hub = app.config().section::<Hub>().clone();
    let project = create!(Project { name: "Probe" }).await?;
    let authentik = service(
        &project,
        AUTHENTIK,
        include_str!("../resources/catalog/authentik.yml"),
        "BIND_IP=127.0.0.1\nPORT=19014\nROOT_URL=http://127.0.0.1:19014/\nDB_PASSWORD=probe\n\
         SECRET_KEY=probe-0123456789-0123456789-0123456789-0123456789\nADMIN_PASSWORD=probe-bootstrap\n"
            .into(),
    )
    .await?;
    let owner = create!(User {
        name: "Probe",
        email: "probe@example.test",
        password: PASSWORD,
    })
    .await?;
    let admin = |username: &str| PendingAdmin {
        username: username.into(),
        name: "Probe Ünïcode".into(),
        email: "probe@example.test".into(),
        password: PASSWORD.into(),
        user_id: Some(owner.id),
    };

    // A fresh install.
    authentik_setup::begin(&authentik, admin("egor")).await?;
    let log = deploy(&hub, &authentik).await?;
    assert!(log.contains("egor can sign in and is an admin"), "{log}");
    let mut setup = AuthentikSetup::of(&authentik).await?;
    assert_eq!(setup.state, SetupState::Ready);
    assert!(setup.pending_admin.is_none());
    let uuid = setup.admin_uuid.clone().expect("the admin's id");
    check(
        &hub,
        &authentik,
        &format!("User.objects.get(uuid='{uuid}').username == 'egor' and User.objects.get(uuid='{uuid}').check_password(ARGS['password'])"),
    )
    .await;
    let retired = "not User.objects.get(username='akadmin').is_active and not User.objects.get(username='akadmin').has_usable_password()";
    check(&hub, &authentik, retired).await;

    // The hub connected itself, for the account that ran the setup and nobody else.
    let panel = wired_panel().await?;
    assert_eq!(panel.state, State::Wired, "{panel:?}");
    assert_eq!(panel.problem, None);
    assert!(SsoProvider::query().first_or_fail().await?.enabled);
    let identity = SsoIdentity::query().first_or_fail().await?;
    assert_eq!((identity.user_id, &identity.subject), (owner.id, &uuid));
    let stranger = async |code: &str| {
        let script = script(&format!("from authentik.core.models import Group\n{code}"), &json!({}));
        shell().await.unwrap().run(&hub, &authentik, &script).await.unwrap();
    };
    stranger("User.objects.create_user('stranger', 'stranger@example.test', 'irrelevant')").await;
    lets_in(&hub, &authentik, authentik::PANEL_SLUG, "egor", true).await;
    lets_in(&hub, &authentik, authentik::PANEL_SLUG, "stranger", false).await;
    // Whoever is added gets in, and wiring it again leaves that alone.
    stranger("User.objects.get(username='stranger').groups.add(Group.objects.get(name='rizzy-hub-panel'))").await;
    lets_in(&hub, &authentik, authentik::PANEL_SLUG, "stranger", true).await;
    let ready = authentik_setup::ready(&authentik).await?.expect("ready");
    sso_wiring::start(&hub, &ready, &["panel".into()]).await?.unwrap();
    assert_eq!(wired_panel().await?.state, State::Wired);
    lets_in(&hub, &authentik, authentik::PANEL_SLUG, "stranger", true).await;
    // It isn't there for what comes next, which needs an Authentik nobody else uses.
    stranger("User.objects.filter(username='stranger').delete()").await;

    // It survives a new deploy, and another database's admin isn't taken for it.
    let log = deploy(&hub, &authentik).await?;
    assert!(log.contains("is still its admin"), "{log}");
    check(&hub, &authentik, retired).await;
    let other = shell()
        .await
        .unwrap()
        .identify(&hub, &authentik, "0c9d6f3e-0000-4000-8000-000000000000")
        .await;
    assert!(matches!(other, Ok(Identity::Different(_))), "{other:?}");

    // Nor is an admin that no longer is one.
    for (change, back) in [
        (
            "User.objects.filter(username='egor').update(is_active=False)",
            "User.objects.filter(username='egor').update(is_active=True)",
        ),
        (
            "User.objects.get(username='egor').groups.clear()",
            "User.objects.get(username='egor').groups.add(Group.objects.get(name='authentik Admins'))",
        ),
    ] {
        let run = async |code: &str| {
            let script = script(&format!("from authentik.core.models import Group\n{code}"), &json!({}));
            shell().await.unwrap().run(&hub, &authentik, &script).await.unwrap();
            shell().await.unwrap().identify(&hub, &authentik, &uuid).await.unwrap()
        };
        assert!(matches!(run(change).await, Identity::Different(_)), "{change}");
        // What was checked before that change can't be put in after it.
        let late = script(
            include_str!("../resources/authentik/apply.py"),
            &json!({
                "admin": uuid,
                "access": null,
                "forget": null,
                "outpost": null,
                "blueprint": "version: 1\nmetadata: {name: late}\nentries:\n  - model: authentik_core.application\n    identifiers: {slug: late}\n    attrs: {name: late}\n",
            }),
        );
        let late = shell().await.unwrap().run(&hub, &authentik, &late).await;
        assert!(late.unwrap_err().contains("nothing was put into it"));
        check(&hub, &authentik, "not Application.objects.filter(slug='late').exists()").await;
        assert_eq!(run(back).await, Identity::Same, "{back}");
    }

    only_what_was_open_stays_open(&hub, &authentik, &uuid).await;

    // It knows which hub account made its admin.
    let completed = shell().await.unwrap().completed(&hub, &authentik, &setup.nonce).await;
    assert_eq!(
        completed,
        Ok(Completion::By(ProvenAdmin {
            uuid: uuid.clone(),
            username: "egor".into(),
            made_by: Some(owner.uuid.to_string()),
        }))
    );

    // A hub restored from before the setup ended takes the same admin over again, whatever is
    // typed, and can't make or change one.
    let forget = async |setup: &mut AuthentikSetup| {
        setup.refresh().await?;
        update!(setup {
            state: SetupState::Incomplete,
            admin_uuid: None,
        })
        .await
    };
    let finish = async |setup: &mut AuthentikSetup, username: &str| {
        authentik_setup::finish(&hub, &authentik, admin(username))
            .await?
            .unwrap();
        while setting_up(&authentik).await? {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        setup.refresh().await
    };
    let run = async |code: &str| {
        let script = script(code, &json!({}));
        shell().await.unwrap().run(&hub, &authentik, &script).await.unwrap();
    };
    let create = async |nonce: &str, attempt: Uuid| {
        shell()
            .await
            .unwrap()
            .create_admin(&hub, &authentik, &admin("late"), nonce, attempt)
            .await
            .unwrap_err()
    };
    let unchanged = format!(
        "User.objects.get(uuid='{uuid}').username == 'egor' and User.objects.get(uuid='{uuid}').check_password(ARGS['password'])"
    );
    forget(&mut setup).await?;
    finish(&mut setup, "renamed").await?;
    assert_eq!(setup.state, SetupState::Ready, "{:?}", setup.failure);
    assert_eq!(setup.admin_uuid.as_deref(), Some(uuid.as_str()));
    assert_eq!(setup.admin_username.as_deref(), Some("egor"));
    forget(&mut setup).await?;
    assert_eq!(
        authentik_setup::next_step(&hub, &authentik).await?,
        authentik_setup::NextStep::Done
    );
    assert!(create(&setup.nonce, uuid7()).await.contains("completed before"));
    // Also when someone woke akadmin up and took the mark off it and the admin.
    run(&format!(
        "User.objects.filter(username='akadmin').update(is_active=True, attributes={{}})\n\
         admin = User.objects.get(uuid='{uuid}')\nadmin.attributes.pop(COMPLETED)\nadmin.save()"
    ))
    .await;
    assert!(create(&setup.nonce, uuid7()).await.contains("completed before"));
    check(&hub, &authentik, &unchanged).await;

    // One that was cut off before its end is carried on with the same account, under a new name,
    // and what is left of an earlier attempt can't touch that admin any more.
    run("for brand in Brand.objects.all():\n    brand.attributes.pop(COMPLETED, None)\n    brand.save()").await;
    forget(&mut setup).await?;
    assert_eq!(
        authentik_setup::next_step(&hub, &authentik).await?,
        authentik_setup::NextStep::Finish
    );
    assert!(create(&setup.nonce, Uuid::nil()).await.contains("A later attempt"));
    finish(&mut setup, "renamed").await?;
    assert_eq!(setup.state, SetupState::Ready, "{:?}", setup.failure);
    assert_eq!(setup.admin_uuid.as_deref(), Some(uuid.as_str()));
    check(
        &hub,
        &authentik,
        &format!("User.objects.get(uuid='{uuid}').username == 'renamed'"),
    )
    .await;
    check(&hub, &authentik, retired).await;

    // Forgejo, whose sign-in has to follow new credentials.
    let mut forgejo = service(
        &project,
        FORGEJO,
        include_str!("../resources/catalog/forgejo.yml"),
        "BIND_IP=127.0.0.1\nPORT=19015\nSSH_PORT=19016\nROOT_URL=http://127.0.0.1:19015/\nDB_PASSWORD=probe\n\
         SECRET_KEY=probe-secret\n"
            .into(),
    )
    .await?;
    let_forgejo_reach_authentik();
    for _ in 0..2 {
        let ready = authentik_setup::ready(&authentik).await?.expect("ready");
        authentik::link(&hub, &mut forgejo, &ready).await.unwrap();
        let log = deploy(&hub, &forgejo).await?;
        assert!(log.contains("✓ Authentik sign-in"), "{log}");
        let id = forgejo.variables()["SSO_CLIENT_ID"].clone();
        let redirect = forgejo_redirect().await;
        assert!(redirect.contains(&id), "{redirect} is not for {id}");
        let stored = podman(&[
            "exec",
            &format!("{FORGEJO}-db"),
            "psql",
            "-U",
            "forgejo",
            "-Atc",
            "SELECT cfg::jsonb->>'ClientSecret' FROM login_source",
        ]);
        assert_eq!(stored.trim(), forgejo.variables()["SSO_CLIENT_SECRET"]);
    }

    // A guard, on the outpost as long as its domain is there.
    let nowhere = create!(Server {
        name: "nowhere",
        host: "127.0.0.1",
        port: 1,
        username: "podman",
        public_key: "",
    })
    .await?;
    let proxy = create!(Proxy { server: &nowhere }).await?;
    let mut guard = create!(ServiceDomain {
        service_id: Some(forgejo.id),
        proxy: &proxy,
        hostname: "guarded.example.test",
        protocol: "http",
        port: 3000,
        public_port: 443,
        authentik_id: Some(authentik.id),
    })
    .await?;
    let ready = authentik_setup::ready(&authentik).await?.expect("ready");
    authentik::sync_guard(&hub, &guard, &ready).await.unwrap();
    let slug = authentik::slug_of_guard(&guard);
    let guards = format!(
        "Outpost.objects.get(managed='goauthentik.io/outposts/embedded').providers.filter(name='{slug}').count()"
    );
    check(&hub, &authentik, &format!("{guards} == 1")).await;
    update!(guard { authentik_id: None }).await?;
    authentik::forget_guard(&hub, &slug, &authentik).await.unwrap();
    check(
        &hub,
        &authentik,
        &format!("{guards} == 0 and not Application.objects.filter(slug='{slug}').exists()"),
    )
    .await;

    // Disconnecting takes the app out of both.
    let slug = forgejo.variables()["SSO_SLUG"].clone();
    check(
        &hub,
        &authentik,
        &format!("Application.objects.filter(slug='{slug}').exists()"),
    )
    .await;
    lets_in(&hub, &authentik, &slug, "renamed", true).await;
    lets_in(&hub, &authentik, &slug, "akadmin", false).await;
    if std::env::var_os("RIZZY_TEST_KEEP").is_none() {
        authentik::unlink(&mut forgejo).await?;
        authentik::forget_client(&hub, &forgejo, Some(&authentik), &slug)
            .await
            .unwrap();
        check(&hub, &authentik, &format!("not Application.objects.filter(slug='{slug}').exists() and not Provider.objects.filter(name='{slug}').exists() and not Group.objects.filter(name='{slug}').exists()")).await;
        let listed = podman(&[
            "exec",
            "--user",
            "git",
            &format!("{FORGEJO}-forgejo"),
            "forgejo",
            "admin",
            "auth",
            "list",
        ]);
        assert!(!listed.contains("authentik"), "{listed}");
    }

    // Someone else's account ends every chance to make an admin, completed or not.
    forget(&mut setup).await?;
    run(
        "User.objects.create_user('someone', 'someone@example.test', 'irrelevant')\n\
         User.objects.filter(username='akadmin').update(is_active=True, attributes={})\n\
         for thing in [*Brand.objects.all(), *User.objects.filter(username='renamed')]:\n    \
         thing.attributes.pop(COMPLETED, None)\n    thing.save()",
    )
    .await;
    assert_eq!(
        authentik_setup::next_step(&hub, &authentik).await?,
        authentik_setup::NextStep::StartOver
    );
    assert!(create("another nonce", uuid7()).await.contains("already has accounts"));
    check(&hub, &authentik, "not User.objects.filter(username='late').exists()").await;

    Ok(())
}
