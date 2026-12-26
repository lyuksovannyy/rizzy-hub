use app::config::hub::Hub;
use app::models::{Deployment, Project, Service, User};
use app::support::deploys;
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};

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

async fn service(project: &str, name: &str) -> laravel::Result<Service> {
    let project = create!(Project { name: project }).await?;

    create!(Service {
        project: &project,
        server_id: None,
        name,
        app_name: Service::app_name_for(name),
        compose: "services:\n  web:\n    image: docker.io/library/nginx:1.27\n",
    })
    .await
}

async fn deployment(service: &Service, status: &str, log: &str) -> laravel::Result<Deployment> {
    create!(Deployment {
        service,
        action: "deploy",
        status,
        trigger: "push",
        log,
        finished_at: laravel::now(),
    })
    .await
}

#[laravel::test]
async fn a_long_history_can_be_paged_to_its_end(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let wiki = service("Lab", "Wiki").await?;
    for _ in 0..120 {
        deployment(&wiki, "succeeded", "▸ Start").await?;
    }
    // Another service's history is not this one's...
    let blog = service("Lab", "Blog").await?;
    let foreign = deployment(&blog, "succeeded", "▸ Start").await?.uuid.to_string();

    let mut seen = Vec::new();
    for page in 1..=5 {
        let answer = app
            .get(format!(
                "/services/{}?tab=deployments&service-deployments.page={page}",
                wiki.uuid
            ))
            .with_cookies_from(&session)
            .await
            .assert_ok()
            .assert_inertia();
        answer
            .equals("deployments.total", 120)
            .equals("deployments.page", page)
            .satisfies("deployments.rows", |rows: Vec<serde_json::Value>| {
                assert!(rows.iter().all(|row| row.get("log").is_none()));
                seen.extend(rows.iter().map(|row| row["uuid"].as_str().unwrap().to_owned()));
                true
            });
    }
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), 120);
    assert!(!seen.contains(&foreign));

    Ok(())
}

#[laravel::test]
async fn deployments_of_every_project_are_in_one_list(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let wiki = service("Дом", "Wiki").await?;
    let blog = service("Public", "Blog").await?;
    deployment(&wiki, "succeeded", "▸ Start\n").await?;
    let failed = deployment(&blog, "failed", "▸ Pull\n\n✗ podman failed:\n  no such image\n").await?;

    let public = Project::find_or_fail(blog.project_id).await?;
    let home = Project::find_or_fail(wiki.project_id).await?;

    let get = async |query: &str| {
        app.get(format!("/deployments?{query}"))
            .with_cookies_from(&session)
            .await
            .assert_ok()
            .assert_inertia()
    };

    get("")
        .await
        .component("Deployments/Index")
        .equals("active", false)
        .equals(
            "projects",
            json!([{ "uuid": public.uuid, "name": "Public" }, { "uuid": home.uuid, "name": "Дом" }]),
        )
        .equals("deployments.total", 2)
        .has_count("deployments.groups", 1)
        .equals("deployments.rows.0.uuid", failed.uuid.to_string())
        .equals("deployments.rows.0.service.name", "Blog")
        .equals("deployments.rows.0.trigger", "push")
        .equals("deployments.rows.0.reason", "podman failed: no such image")
        .missing("deployments.rows.0.id");
    get("deployments.group=project")
        .await
        .equals("deployments.groups.0.label", "Public")
        .equals("deployments.groups.1.key", home.uuid.to_string());
    get("deployments.q=дом").await.equals("deployments.total", 1);
    get("deployments.q=no+such+image").await.equals("deployments.total", 1);
    // The log of one that went well is not a reason...
    get("deployments.q=Start").await.equals("deployments.total", 0);
    get("deployments.f.status=failed").await.equals("deployments.total", 1);
    get("deployments.f.status=exploded")
        .await
        .equals("deployments.total", 0);
    get("deployments.f.trigger=manual").await.equals("deployments.total", 0);
    get("deployments.f.project=Public").await.equals("deployments.total", 0);

    Ok(())
}

#[laravel::test]
async fn projects_of_one_name_are_filtered_apart(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let first = service("Playground", "Wiki").await?;
    let second = service("Playground", "Blog").await?;
    deployment(&first, "succeeded", "").await?;
    deployment(&second, "succeeded", "").await?;
    let project = Project::find_or_fail(first.project_id).await?;

    app.get(format!("/deployments?deployments.f.project={}", project.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("projects", 2)
        .equals("deployments.total", 1)
        .equals("deployments.rows.0.service.name", "Wiki");

    Ok(())
}

#[laravel::test]
async fn a_rollback_is_filtered_by_its_own_name(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let wiki = service("Lab", "Wiki").await?;
    let mut rolled_back = deployment(&wiki, "succeeded", "").await?;
    update!(rolled_back {
        trigger: Some("rollback".to_owned())
    })
    .await?;
    // From before the hub kept who asked...
    let mut old = deployment(&wiki, "succeeded", "").await?;
    update!(old {
        trigger: None::<String>
    })
    .await?;

    for (action, found) in [("rollback", &rolled_back), ("deploy", &old)] {
        app.get(format!("/services/{}?service-deployments.f.action={action}", wiki.uuid))
            .with_cookies_from(&session)
            .await
            .assert_ok()
            .assert_inertia()
            .equals("deployments.total", 1)
            .equals("deployments.rows.0.uuid", found.uuid.to_string());
    }

    Ok(())
}

#[laravel::test]
async fn a_service_groups_its_deployments_by_what_they_did(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let wiki = service("Lab", "Wiki").await?;
    for (action, trigger) in [("deploy", "push"), ("stop", "manual"), ("deploy", "rollback")] {
        let mut done = deployment(&wiki, "succeeded", "").await?;
        update!(done {
            action,
            trigger: Some(trigger.to_owned())
        })
        .await?;
    }
    create!(Deployment {
        service: &wiki,
        action: "restore",
        status: "running",
        runner: deploys::runner(),
        heartbeat_at: laravel::now(),
    })
    .await?;

    app.get(format!("/services/{}", wiki.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia()
        // What runs now leads, not at the end with its kind.
        .equals(
            "deployments.groups",
            json!([
                { "key": "active", "count": 1 },
                { "key": "deploy", "count": 1 },
                { "key": "rollback", "count": 1 },
                { "key": "stop", "count": 1 },
            ]),
        )
        .equals("deployments.rows.0.action", "restore")
        .equals("deployments.rows.2.trigger", "rollback");

    Ok(())
}

#[laravel::test]
async fn a_log_is_fetched_on_its_own(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let wiki = service("Lab", "Wiki").await?;
    let deployment = deployment(&wiki, "succeeded", "▸ Start\n").await?;

    app.get(format!("/deployments/{}/log", deployment.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_json_path("log", "▸ Start\n")
        .assert_json_path("status", "succeeded");
    app.get(format!("/deployments/{}/log", deployment.id))
        .with_cookies_from(&session)
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn the_service_page_knows_what_runs_whatever_the_list_shows(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let wiki = service("Lab", "Wiki").await?;
    create!(Deployment {
        service: &wiki,
        status: "running",
        runner: deploys::runner(),
        heartbeat_at: laravel::now(),
        created_at: Timestamp::now() - 1.hour(),
    })
    .await?;

    app.get(format!("/services/{}?service-deployments.f.status=failed", wiki.uuid))
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("deployments.total", 0)
        .equals("activity.deploying", true)
        .equals("activity.backing_up", false)
        .equals("latest_deployment.status", "running");

    Ok(())
}

#[laravel::test]
async fn a_deployment_says_who_asked_for_it(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let wiki = service("Lab", "Wiki").await?;
    let blog = service("Lab", "Blog").await?;

    app.post(format!("/services/{}/deployments", wiki.uuid))
        .with_cookies_from(&session)
        .from(&format!("/services/{}", wiki.uuid))
        .await
        .assert_redirect();
    let hub = app.config().section::<Hub>().clone();
    deploys::start_or_wait(&blog, hub).await?;

    let triggers = Deployment::query()
        .order_by(Deployment::id.asc())
        .pluck(Deployment::trigger)
        .await?;
    assert_eq!(triggers, [Some("manual".to_owned()), Some("push".to_owned())]);

    Ok(())
}
