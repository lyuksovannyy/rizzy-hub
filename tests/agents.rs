use app::models::{AgentInstance, BackupCopy, BackupRemoval, Project, S3Destination, Server, Service, User};
use laravel::http::client;
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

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

/// Port 1 on loopback refuses at once, so background deploys and pairing fail fast.
async fn server(name: &str, wg_address: Option<&str>) -> laravel::Result<Server> {
    create!(Server {
        name,
        host: "127.0.0.1",
        port: 1,
        username: "podman",
        public_key: "",
        wg_address: wg_address,
    })
    .await
}

async fn install(app: &Application, session: &TestResponse, server: &Server) {
    app.post(format!("/ai/servers/{}/instance", server.uuid))
        .with_cookies_from(session)
        .from("/apps/t3code")
        .await
        .assert_redirect_to("/apps/t3code");
}

#[laravel::test]
async fn t3_code_installs_as_a_service_bound_to_wireguard_and_the_first_is_main(
    app: Application,
) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let vps = server("vps", Some("10.213.7.1")).await?;
    let home = server("home", Some("10.213.7.2")).await?;

    install(&app, &session, &vps).await;
    install(&app, &session, &home).await;

    let project = Project::query().first().await?.expect("AI project");
    assert_eq!(project.name, "AI");
    let services = Service::query().get().await?;
    assert_eq!(services.len(), 2, "both share the one AI project");
    assert!(services.iter().all(|s| s.project_id == project.id));

    let first = AgentInstance::for_server(&vps).await?.expect("installed");
    let second = AgentInstance::for_server(&home).await?.expect("installed");
    assert!(first.main);
    assert!(!second.main);

    let env = Service::find_or_fail(first.service_id).await?.variables();
    assert_eq!(env["BIND_IP"], "10.213.7.1");
    assert_eq!(env["PORT"], "3773");
    assert_eq!(env["T3_VERSION"], "0.1.16");
    let ca = String::from_utf8(hex::decode(&env["HUB_CA"]).expect("hex")).expect("utf-8");
    assert!(ca.starts_with("-----BEGIN CERTIFICATE-----"));
    app.assert_database_count("deployments", 2).await;

    Ok(())
}

#[laravel::test]
async fn a_server_outside_wireguard_or_with_t3_code_already_is_refused(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let outside = server("outside", None).await?;
    let vps = server("vps", Some("10.213.7.1")).await?;

    install(&app, &session, &outside).await;
    install(&app, &session, &vps).await;
    install(&app, &session, &vps).await;

    app.assert_database_count("agent_instances", 1).await;
    app.assert_database_count("services", 1).await;

    Ok(())
}

#[laravel::test]
async fn the_app_page_shows_the_copies_and_the_coding_agents(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    server("alpha", Some("10.213.7.1")).await?;
    let zulu = server("zulu", Some("10.213.7.2")).await?;
    install(&app, &session, &zulu).await;
    let mut instance = AgentInstance::for_server(&zulu).await?.expect("installed");
    update!(instance {
        pairing: Some("Main instance, linked to 0 of 1.")
    })
    .await?;

    app.get("/ai")
        .with_cookies_from(&session)
        .await
        .assert_redirect_to("/apps/t3code");
    app.get("/apps/t3code")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .component("Apps/Show")
        .has_count("app.installs", 1)
        .equals("app.installs.0.host.name", "zulu")
        .equals("app.installs.0.main", true)
        .equals("app.installs.0.link", "Main instance, linked to 0 of 1.")
        .equals("app.installs.0.url", serde_json::Value::Null)
        .equals("harnesses.0.chosen", true);
    app.get("/apps/grafana")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals("harnesses", serde_json::Value::Null);

    Ok(())
}

#[laravel::test]
async fn another_instance_can_become_main(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let vps = server("vps", Some("10.213.7.1")).await?;
    let home = server("home", Some("10.213.7.2")).await?;
    install(&app, &session, &vps).await;
    install(&app, &session, &home).await;

    app.put(format!("/ai/servers/{}/main", home.uuid))
        .with_cookies_from(&session)
        .from("/apps/t3code")
        .await
        .assert_redirect_to("/apps/t3code");

    assert!(!AgentInstance::for_server(&vps).await?.expect("vps").main);
    assert!(AgentInstance::for_server(&home).await?.expect("home").main);

    Ok(())
}

#[laravel::test]
async fn opening_an_instance_without_an_https_address_explains_why(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let vps = server("vps", Some("10.213.7.1")).await?;
    install(&app, &session, &vps).await;

    app.post(format!("/ai/servers/{}/sign-in", vps.uuid))
        .with_cookies_from(&session)
        .from("/apps/t3code")
        .await
        .assert_redirect_to("/apps/t3code");

    Ok(())
}

#[laravel::test]
async fn t3_code_on_the_hub_machine_stays_off_the_lan(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let mut hub = server("hub", Some("10.213.7.1")).await?;
    update!(hub { local: true }).await?;

    install(&app, &session, &hub).await;

    let instance = AgentInstance::for_server(&hub).await?.expect("installed");
    let mut service = Service::find_or_fail(instance.service_id).await?;
    assert_eq!(service.server_id, None);
    let env = service.variables();
    assert_eq!(env["BIND_IP"], "10.213.7.1");
    assert_eq!(env["ROOT_URL"], "http://10.213.7.1:3773/");

    let moved = service
        .env
        .as_deref()
        .cloned()
        .unwrap_or_default()
        .replace("10.213.7.1", "0.0.0.0");
    update!(service { env: Some(moved) }).await?;
    let current = service.compose.clone();
    update!(service {
        compose: current.replace(" && rm -rf", " && true ||")
    })
    .await?;
    app::support::agents::keep_current(&mut service).await?;
    let service = Service::find_or_fail(instance.service_id).await?;
    assert_eq!(service.variables()["BIND_IP"], "10.213.7.1");
    assert_eq!(service.compose, current, "takes the hub's Compose file");

    Ok(())
}

#[laravel::test]
async fn a_server_joining_the_network_gets_t3_code_once_it_is_set_up(app: Application) -> laravel::Result<()> {
    let hub = app.config().section::<app::config::hub::Hub>().clone();
    let vps = server("vps", Some("10.213.7.1")).await?;
    let home = server("home", Some("10.213.7.2")).await?;

    assert!(
        app::support::agents::joined(&hub, &vps).await?.is_none(),
        "not set up yet"
    );
    assert!(AgentInstance::for_server(&vps).await?.is_none());

    for server in [&vps, &home] {
        assert!(app::support::agents::install(&hub, server).await?.is_ok());
    }
    let late = server("late", Some("10.213.7.3")).await?;
    assert!(app::support::agents::joined(&hub, &late).await?.is_some());
    assert!(AgentInstance::for_server(&late).await?.is_some());
    assert!(AgentInstance::for_server(&home).await?.is_some());

    Ok(())
}

#[laravel::test]
async fn only_the_main_instance_opens(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let vps = server("vps", Some("10.213.7.1")).await?;
    let home = server("home", Some("10.213.7.2")).await?;
    install(&app, &session, &vps).await;
    install(&app, &session, &home).await;

    let refused = app
        .post(format!("/ai/servers/{}/sign-in", home.uuid))
        .with_cookies_from(&session)
        .from("/apps/t3code")
        .await;
    refused.assert_redirect_to("/apps/t3code");
    app.get("/apps/t3code")
        .with_cookies_from(&session)
        .with_cookies_from(&refused)
        .await
        .assert_inertia()
        .flash("error", "Open the main instance; home is reached through it.");

    Ok(())
}

#[laravel::test]
async fn the_oldest_instance_takes_over_when_the_main_one_is_gone(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let vps = server("vps", Some("10.213.7.1")).await?;
    let home = server("home", Some("10.213.7.2")).await?;
    install(&app, &session, &vps).await;
    install(&app, &session, &home).await;
    AgentInstance::for_server(&vps).await?.expect("main").delete().await?;

    let hub = app.config().section::<app::config::hub::Hub>().clone();
    app::support::agents::pair(&hub).await?;

    assert!(AgentInstance::for_server(&home).await?.expect("left").main);

    Ok(())
}

#[laravel::test]
async fn the_chosen_coding_agents_go_to_every_instance_and_new_ones(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let vps = server("vps", Some("10.213.7.1")).await?;
    let home = server("home", Some("10.213.7.2")).await?;
    install(&app, &session, &vps).await;
    let first = AgentInstance::for_server(&vps).await?.expect("installed");
    assert_eq!(
        Service::find_or_fail(first.service_id).await?.variables()["T3_NPM"],
        "@anthropic-ai/claude-code @openai/codex",
        "Claude Code and Codex until chosen otherwise"
    );

    app.put("/ai/harnesses")
        .with_cookies_from(&session)
        .from("/apps/t3code")
        .json(serde_json::json!({ "harnesses": ["oh-my-pi", "codex", "unknown"] }))
        .await
        .assert_redirect_to("/apps/t3code");
    install(&app, &session, &home).await;

    for server in [&vps, &home] {
        let instance = AgentInstance::for_server(server).await?.expect("installed");
        let mut service = Service::find_or_fail(instance.service_id).await?;
        app::support::agents::keep_current(&mut service).await?;
        let env = Service::find_or_fail(instance.service_id).await?.variables();
        assert_eq!(env["T3_HARNESSES"], "codex oh-my-pi");
        assert_eq!(env["T3_NPM"], "@openai/codex bun @oh-my-pi/pi-coding-agent");
    }
    app.assert_database_count("deployments", 3).await;

    Ok(())
}

/// Waits for the background operations on T3 Code, which fail at once against port 1.
async fn idle() -> laravel::Result<()> {
    for _ in 0..50 {
        let mut busy = false;
        for service in Service::query().get().await? {
            busy |= app::support::deploys::busy(&service).await?;
        }
        if !busy {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }

    Ok(())
}

#[laravel::test]
async fn uninstalling_the_main_instance_leaves_another_one_to_open(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let vps = server("vps", Some("10.213.7.1")).await?;
    let home = server("home", Some("10.213.7.2")).await?;
    install(&app, &session, &vps).await;
    install(&app, &session, &home).await;
    idle().await?;
    let uninstall = async |form: &[(&str, &str)]| {
        app.delete(format!("/ai/servers/{}/instance", vps.uuid))
            .with_cookies_from(&session)
            .from("/apps/t3code")
            .form(form)
            .await
            .assert_redirect_to("/apps/t3code");
    };

    uninstall(&[]).await;
    app.assert_database_has("deployments", json!({ "action": "remove" }))
        .await;
    idle().await?;
    // The server didn't answer, so T3 Code still runs there with everybody's sessions.
    assert!(AgentInstance::for_server(&vps).await?.expect("not removed").main);
    assert!(!AgentInstance::for_server(&home).await?.expect("left").main);

    uninstall(&[("forget", "1")]).await;
    assert!(AgentInstance::for_server(&vps).await?.is_none());
    assert!(AgentInstance::for_server(&home).await?.expect("left").main);
    app.assert_database_count("services", 1).await;
    app.assert_database_count("app_installs", 1).await;

    Ok(())
}

#[laravel::test]
async fn an_uninstall_takes_the_backups_along_only_when_asked(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let vps = server("vps", Some("10.213.7.1")).await?;
    create!(S3Destination {
        name: "garage",
        endpoint: "http://10.213.7.9:3900",
        region: "garage",
        bucket: "backups",
        access_key: "GK1",
        secret_key: "secret",
    })
    .await?;
    let http = client::fake();
    let deletions = || {
        let is_delete = |url: &str, method: &str| method == "DELETE" && url.contains("home.tar.gz");
        http.recorded()
            .iter()
            .filter(|(request, _)| is_delete(request.url(), request.method().as_str()))
            .count()
    };
    for (form, deleted) in [(vec![("forget", "1")], 0), (vec![("forget", "1"), ("backups", "1")], 1)] {
        install(&app, &session, &vps).await;
        idle().await?;
        let instance = AgentInstance::for_server(&vps).await?.expect("installed");
        let service = Service::find_or_fail(instance.service_id).await?;
        let mut backup = app::support::backups::create(&service, "manual").await?;
        update!(backup {
            status: "succeeded",
            volumes: Some("home".to_owned())
        })
        .await?;
        update!(BackupCopy::query() { status: "succeeded" }).await?;
        let page = app.get("/apps/t3code").with_cookies_from(&session).await;
        page.assert_ok()
            .assert_inertia()
            .equals("app.installs.0.stored", json!({ "count": 1, "on": ["garage"] }));

        app.delete(format!("/ai/servers/{}/instance", vps.uuid))
            .with_cookies_from(&session)
            .form(form)
            .await
            .assert_redirect();
        for _ in 0..50 {
            if BackupRemoval::query().count().await? == 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(deletions(), deleted);
    }

    Ok(())
}

/// On the hub's own machine, whose stand-in for Podman says yes to everything.
#[laravel::test(app = app::testing::with_fake_podman)]
async fn the_main_role_moves_once_the_main_instance_is_removed(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let mut hub = server("hub", Some("10.213.7.1")).await?;
    update!(hub { local: true }).await?;
    let home = server("home", Some("10.213.7.2")).await?;
    install(&app, &session, &hub).await;
    install(&app, &session, &home).await;
    idle().await?;

    app.delete(format!("/ai/servers/{}/instance", hub.uuid))
        .with_cookies_from(&session)
        .from("/apps/t3code")
        .await
        .assert_redirect_to("/apps/t3code");
    for _ in 0..100 {
        if AgentInstance::for_server(&home).await?.expect("left").main {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }

    assert!(AgentInstance::for_server(&hub).await?.is_none());
    assert!(AgentInstance::for_server(&home).await?.expect("left").main);

    Ok(())
}

#[laravel::test]
async fn forgetting_the_main_instance_on_its_own_page_hands_the_role_over(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let vps = server("vps", Some("10.213.7.1")).await?;
    let home = server("home", Some("10.213.7.2")).await?;
    install(&app, &session, &vps).await;
    install(&app, &session, &home).await;
    idle().await?;
    let main = AgentInstance::for_server(&vps).await?.expect("installed");
    let service = Service::find_or_fail(main.service_id).await?;

    app.delete(format!("/services/{}", service.uuid))
        .with_cookies_from(&session)
        .form([("forget", "1")])
        .await
        .assert_redirect();

    assert!(AgentInstance::for_server(&home).await?.expect("left").main);

    Ok(())
}
