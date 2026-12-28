use app::config::hub::Hub;
use app::models::{
    AppInstall, Deployment, InstallRole, Notification, Project, Proxy, Server, Service, ServiceDomain, User,
};
use app::support::deploys;
use laravel::db::Json;
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

const COMPOSE: &str = "services:\n  web:\n    image: docker.io/library/nginx:1.27\n    ports: ['8080:80']\n    volumes: ['site:/usr/share/nginx/html']\nvolumes:\n  site:\n";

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

async fn service(project: &Project) -> laravel::Result<Service> {
    create!(Service {
        project: project,
        server_id: None,
        name: "Blog",
        app_name: "blog-abc123",
        compose: COMPOSE,
    })
    .await
}

#[laravel::test]
async fn a_compose_file_becomes_a_service_on_the_chosen_machine(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;

    app.post("/projects")
        .with_cookies_from(&session)
        .form([("name", "Home lab")])
        .await
        .assert_redirect();
    let project = Project::query().first().await?.expect("project created");

    app.post(format!("/projects/{}/services", project.uuid))
        .with_cookies_from(&session)
        .form([
            ("name", "My Blog"),
            ("server", "local"),
            ("compose", COMPOSE),
            ("env", "TAG=1.27"),
        ])
        .await
        .assert_redirect();

    let service = Service::query().first().await?.expect("service created");
    assert_eq!(service.project_id, project.id);
    assert_eq!(service.server_id, None);
    assert!(service.app_name.starts_with("my-blog-"));
    assert_eq!(service.variables().get("TAG").map(String::as_str), Some("1.27"));

    app.get(format!("/services/{}", service.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok();

    Ok(())
}

#[laravel::test]
async fn a_compose_file_the_deploy_would_refuse_is_refused_on_the_form(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let project = create!(Project { name: "Lab" }).await?;
    let path = format!("/projects/{}", project.uuid);

    app.post(format!("{path}/services"))
        .with_cookies_from(&session)
        .from(&path)
        .form([
            ("name", "Builder"),
            ("server", "local"),
            ("compose", "services:\n  app:\n    build: .\n"),
        ])
        .await
        .assert_redirect_back_with_errors(&["compose"]);

    assert!(Service::query().first().await?.is_none());

    Ok(())
}

#[laravel::test]
async fn deploying_records_a_deployment(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let project = create!(Project { name: "Lab" }).await?;
    let service = service(&project).await?;

    app.post(format!("/services/{}/deployments", service.uuid))
        .with_cookies_from(&session)
        .from(&format!("/services/{}", service.uuid))
        .await
        .assert_redirect();

    app.assert_database_has("deployments", json!({ "service_id": service.id, "action": "deploy" }))
        .await;

    Ok(())
}

#[laravel::test]
async fn a_second_deploy_waits_for_the_first(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let project = create!(Project { name: "Lab" }).await?;
    let service = service(&project).await?;
    create!(Deployment {
        service: &service,
        status: "running",
        runner: deploys::runner(),
    })
    .await?;

    app.post(format!("/services/{}/deployments", service.uuid))
        .with_cookies_from(&session)
        .from(&format!("/services/{}", service.uuid))
        .await
        .assert_redirect();

    let count = Deployment::query()
        .filter(Deployment::service_id.eq(service.id))
        .count()
        .await?;
    assert_eq!(count, 1);

    Ok(())
}

#[laravel::test]
async fn a_deploy_cut_off_by_a_hub_restart_stops_blocking(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let project = create!(Project { name: "Lab" }).await?;
    let service = service(&project).await?;
    let orphan = create!(Deployment {
        service: &service,
        status: "running",
        runner: "an-earlier-hub",
        heartbeat_at: laravel::now().timestamp() - 3.minutes(),
    })
    .await?;

    app.post(format!("/services/{}/deployments", service.uuid))
        .with_cookies_from(&session)
        .from(&format!("/services/{}", service.uuid))
        .await
        .assert_redirect();

    let orphan = Deployment::find_or_fail(orphan.id).await?;
    assert_eq!(orphan.status, "failed");
    assert!(orphan.log.unwrap_or_default().contains("hub restarted"));
    assert!(orphan.finished_at.is_some());
    let count = Deployment::query()
        .filter(Deployment::service_id.eq(service.id))
        .count()
        .await?;
    assert_eq!(count, 2);

    Ok(())
}

#[laravel::test]
async fn projects_and_servers_in_use_are_kept(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let project = create!(Project { name: "Lab" }).await?;
    let server = create!(Server {
        name: "nas",
        host: "nas.lan",
        username: "podman",
        public_key: "",
    })
    .await?;
    create!(Service {
        project: &project,
        server_id: Some(server.id),
        name: "Blog",
        app_name: "blog-abc123",
        compose: COMPOSE,
    })
    .await?;

    app.delete(format!("/projects/{}", project.uuid))
        .with_cookies_from(&session)
        .from("/projects")
        .await
        .assert_redirect_to("/projects");
    app.delete(format!("/servers/{}", server.uuid))
        .with_cookies_from(&session)
        .from("/servers")
        .await
        .assert_redirect_to("/servers");

    app.assert_model_exists(&project).await;
    app.assert_model_exists(&server).await;

    Ok(())
}

#[laravel::test]
async fn forgetting_a_service_leaves_its_machine_alone(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let project = create!(Project { name: "Lab" }).await?;
    let service = service(&project).await?;

    app.delete(format!("/services/{}", service.uuid))
        .with_cookies_from(&session)
        .form([("forget", "1")])
        .await
        .assert_redirect_to(format!("/projects/{}", project.uuid));

    app.assert_model_missing(&service).await;
    assert_eq!(
        Deployment::query().count().await?,
        0,
        "forgetting runs nothing on the machine"
    );

    Ok(())
}

#[laravel::test]
async fn projects_keep_their_tags_trimmed_and_deduplicated(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;

    app.post("/projects")
        .with_cookies_from(&session)
        .form([("name", "Home lab"), ("tags", " Infra, storage,,infra ")])
        .await
        .assert_redirect();
    let project = Project::query().first().await?.expect("project created");
    assert_eq!(project.tags.0, ["Infra", "storage"]);

    app.put(format!("/projects/{}", project.uuid))
        .with_cookies_from(&session)
        .form([("name", "Lab"), ("tags", "")])
        .await
        .assert_redirect();
    let project = Project::find_or_fail(project.id).await?;
    assert_eq!(project.name, "Lab");
    assert!(project.tags.0.is_empty());

    Ok(())
}

#[laravel::test]
async fn project_lists_say_what_runs_where_without_the_compose_files(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let project = create!(Project { name: "Lab" }).await?;
    let blog = service(&project).await?;
    let nas = create!(Server {
        name: "nas",
        host: "nas.lan",
        username: "podman",
        public_key: "",
    })
    .await?;
    create!(Service {
        project: &project,
        server_id: Some(nas.id),
        name: "Wiki",
        app_name: "wiki-abc123",
        compose: COMPOSE,
    })
    .await?;
    for (action, status) in [("deploy", "failed"), ("deploy", "succeeded"), ("stop", "failed")] {
        create!(Deployment {
            service: &blog,
            action,
            status,
            log: Some("a long log".to_owned()),
        })
        .await?;
    }

    app.get("/projects")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .component("Projects/Index")
        .has("projects.0.services.0.status")
        .equals("projects.0.backup_followers", [0, 0])
        .missing("projects.0.services.0.compose")
        .missing("projects.0.services.0.server.uuid")
        .satisfies("projects.0.services.1.server.name", |name: String| name == "nas");
    app.get(format!("/projects/{}", project.uuid))
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .component("Projects/Show")
        .missing("services.0.compose")
        .missing("services.0.last_deploy.log")
        .satisfies("services.0.last_deploy.status", |status: String| status == "succeeded")
        .missing("services.1.last_deploy.status");

    Ok(())
}

#[laravel::test]
async fn deleting_a_project_leads_back_to_the_list_as_it_was(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let listed = create!(Project { name: "Listed" }).await?;
    let opened = create!(Project { name: "Opened" }).await?;

    app.delete(format!("/projects/{}", listed.uuid))
        .with_cookies_from(&session)
        .from("/projects?projects.f.tags=web")
        .await
        .assert_redirect_to("/projects?projects.f.tags=web");
    // Its own page is gone with it...
    app.delete(format!("/projects/{}", opened.uuid))
        .with_cookies_from(&session)
        .from(&format!("/projects/{}", opened.uuid))
        .await
        .assert_redirect_to("/projects");

    assert!(!Project::query().exists().await?);

    Ok(())
}

#[laravel::test]
async fn the_search_knows_everything_with_a_name_once_unlocked(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let project = create!(Project {
        name: "Website",
        summary: Some("What visitors see".to_owned()),
        icon: Some("star".to_owned()),
        color: Some("pink".to_owned()),
    })
    .await?;
    let blog = service(&project).await?;

    app.get("/search").await.assert_redirect_to("/login");
    let answer = app.get("/search").with_cookies_from(&session).await;

    answer.assert_ok().assert_json(serde_json::json!({ "hits": [
        {
            "kind": "service", "title": "Blog", "place": "Website", "href": format!("/services/{}", blog.uuid),
            "summary": null, "icon": null, "color": null,
        },
        {
            "kind": "project", "title": "Website", "place": "", "href": format!("/projects/{}", project.uuid),
            "summary": "What visitors see", "icon": "star", "color": "pink",
        },
    ] }));
    Ok(())
}

#[laravel::test]
async fn a_project_takes_a_summary_an_icon_and_a_colour(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let project = create!(Project {
        name: "Lab",
        tags: Json(vec!["home lab".to_owned(), "infra".to_owned()]),
    })
    .await?;
    let path = format!("/projects/{}", project.uuid);
    let save = |fields: Vec<(&'static str, &'static str)>| {
        app.put(&path)
            .with_cookies_from(&session)
            .from(&path)
            .form([vec![("name", "Lab"), ("tags", "home lab,infra")], fields].concat())
    };

    save(vec![
        ("summary", "What runs at home"),
        ("icon", "brand:redis"),
        ("color", "teal"),
    ])
    .await
    .assert_redirect_to(&path);
    let saved = Project::find_or_fail(project.id).await?;
    // Chips come from the list, so a tag with a space stays one.
    assert_eq!(saved.tags.0, ["home lab", "infra"]);
    assert_eq!(saved.summary.as_deref(), Some("What runs at home"));
    assert_eq!(saved.icon.as_deref(), Some("brand:redis"));
    assert_eq!(saved.color.as_deref(), Some("teal"));

    save(vec![("icon", "container:/data/icon.png"), ("color", "red")])
        .await
        .assert_redirect_back_with_errors(&["icon", "color"]);

    save(vec![("summary", ""), ("icon", ""), ("color", "")])
        .await
        .assert_redirect_to(&path);
    let plain = Project::find_or_fail(project.id).await?;
    assert_eq!((plain.summary, plain.icon, plain.color), (None, None, None));

    Ok(())
}

#[laravel::test]
async fn projects_come_with_the_looks_of_what_they_name_and_the_tags_in_use(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    for tags in [vec!["infra", "home lab"], vec!["Infra"]] {
        let tags = tags.into_iter().map(str::to_owned).collect();
        create!(Project {
            name: "Tagged",
            tags: Json(tags)
        })
        .await?;
    }
    let project = create!(Project { name: "Lab" }).await?;
    let nas = create!(Server {
        name: "nas",
        host: "nas.lan",
        username: "podman",
        public_key: "",
        icon: Some("home".to_owned()),
        color: Some("violet".to_owned()),
    })
    .await?;
    create!(Server {
        name: "homelab",
        host: "host.containers.internal",
        username: "egor",
        public_key: "",
        local: true,
        color: Some("green".to_owned()),
    })
    .await?;
    let here = service(&project).await?;
    create!(AppInstall {
        app_key: "grafana",
        role: InstallRole::Instance,
        service_id: here.id,
    })
    .await?;
    create!(Service {
        project: &project,
        server_id: Some(nas.id),
        name: "Wiki",
        app_name: "wiki-abc123",
        compose: COMPOSE,
        icon: Some("star".to_owned()),
    })
    .await?;

    app.get(format!("/projects/{}", project.uuid))
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals("services.0.icon", "brand:grafana")
        // The form edits the person's own choice, so the logo must not pass for one.
        .equals("services.0.own_icon", json!(null))
        .equals("services.0.app_icon", "brand:grafana")
        .equals("services.0.server", json!(null))
        .equals("services.1.icon", "star")
        .equals("services.1.own_icon", "star")
        .equals("services.1.app_icon", json!(null))
        .equals(
            "services.1.server",
            json!({ "uuid": nas.uuid, "name": "nas", "icon": "home", "color": "violet" }),
        )
        .equals(
            "this_machine",
            json!({ "name": "homelab", "icon": null, "color": "green" }),
        )
        .equals(
            "known_tags",
            json!([{ "tag": "home lab", "count": 1 }, { "tag": "infra", "count": 2 }]),
        );

    Ok(())
}

#[laravel::test]
async fn a_service_is_opened_at_its_web_address_with_the_widest_reach(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let project = create!(Project { name: "Lab" }).await?;
    let blog = service(&project).await?;
    let vps = create!(Server {
        name: "vps",
        host: "vps.example.com",
        username: "podman",
        public_key: "",
    })
    .await?;
    let proxy = create!(Proxy { server_id: vps.id }).await?;
    for (hostname, scope, protocol, managed) in [
        ("lab-blog-abc123.internal", "internal", "http", true),
        ("blog.lan", "lan", "http", false),
        ("blog.example.com", "public", "http", false),
        ("a.example.com", "public", "tcp", false),
    ] {
        create!(ServiceDomain {
            service_id: Some(blog.id),
            proxy_id: proxy.id,
            hostname,
            port: 8080,
            public_port: 443,
            scope,
            protocol,
            managed,
        })
        .await?;
    }

    app.get(format!("/projects/{}", project.uuid))
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals("services.0.address", "blog.example.com");

    Ok(())
}

#[laravel::test]
async fn projects_say_which_services_have_a_deploy_under_way_or_waiting(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let project = create!(Project { name: "Lab" }).await?;
    let blog = service(&project).await?;
    create!(Service {
        project: &project,
        name: "Wiki",
        app_name: "wiki-abc123",
        compose: COMPOSE,
        status: "running",
    })
    .await?;
    let mut deploy = create!(Deployment {
        service: &blog,
        status: "waiting",
    })
    .await?;
    let busy = async || app.get("/projects").with_cookies_from(&session).await.assert_inertia();

    // Its own status says nothing yet while a deploy waits.
    busy()
        .await
        .equals("projects.0.services.0.status", "new")
        .equals("projects.0.services.0.busy", true)
        .equals("projects.0.services.1.busy", false);

    update!(deploy { status: "failed" }).await?;
    busy().await.equals("projects.0.services.0.busy", false);

    Ok(())
}

#[laravel::test]
async fn a_new_service_starts_blank_and_opens_on_its_compose_tab(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let project = create!(Project { name: "Lab" }).await?;

    let created = app
        .post(format!("/projects/{}/services", project.uuid))
        .with_cookies_from(&session)
        .form([("name", "Wiki"), ("server", "local"), ("summary", "Notes and recipes")])
        .await;

    let service = Service::query().first().await?.expect("service created");
    created.assert_redirect_to(format!("/services/{}?tab=compose", service.uuid));
    assert!(service.is_blank());
    assert_eq!(service.status, "new");
    assert_eq!(service.summary.as_deref(), Some("Notes and recipes"));

    app.get(format!("/services/{}", service.uuid))
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .component("Services/Show")
        .equals("blank", true)
        .equals("stack.error", json!(null));
    app.get(format!("/projects/{}", project.uuid))
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals("services.0.blank", true)
        .equals("services.0.summary", "Notes and recipes")
        .missing("services.0.compose");

    Ok(())
}

#[laravel::test]
async fn a_blank_service_is_not_deployed_and_alerts_nobody(app: Application) -> laravel::Result<()> {
    let hub = Hub::clone(app.config().section::<Hub>());
    let session = unlocked(&app).await?;
    let project = create!(Project { name: "Lab" }).await?;
    let blank = create!(Service {
        project: &project,
        name: "Wiki",
        app_name: "wiki-abc123",
        compose: "",
    })
    .await?;
    let page = format!("/services/{}", blank.uuid);

    app.post(format!("{page}/deployments"))
        .with_cookies_from(&session)
        .from(&page)
        .await
        .assert_redirect_to(&page);
    app.get(&page)
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .flash("error", deploys::BLANK);
    let pushed = deploys::start_or_wait(&blank, hub).await;
    assert!(pushed.is_err());

    assert_eq!(Deployment::query().count().await?, 0);
    assert_eq!(Notification::query().count().await?, 0);
    assert_eq!(Service::find_or_fail(blank.id).await?.status, "new");

    Ok(())
}
