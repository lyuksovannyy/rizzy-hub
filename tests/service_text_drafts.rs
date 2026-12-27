//! Unsaved texts of a service page: the browser keeps them, but only an unlocked hub can read them.

use app::models::{Project, Service};
use laravel::crypt;
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

mod wiki;

use wiki::unlocked;

const COMPOSE: &str = "  services:\n    web:\n      image: nginx\n      environment: [PASSWORD=hunter2]\n\n";

async fn service(name: &str) -> laravel::Result<Service> {
    let project = create!(Project { name: "Lab" }).await?;

    create!(Service {
        project: &project,
        name,
        app_name: name.to_lowercase(),
        compose: "",
    })
    .await
}

async fn send(app: &Application, session: &TestResponse, service: &Service, body: Value) -> TestResponse {
    app.post(format!("/services/{}/text-drafts", service.uuid))
        .with_cookies_from(session)
        .json(body)
        .await
}

#[laravel::test]
async fn a_draft_is_sealed_and_opens_as_it_was(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let service = service("Blog").await?;
    let content = json!({
        "service": service.uuid, "path": "compose.yaml", "compose": COMPOSE, "compose_opened": "abc",
    });

    let answer: Value = send(&app, &session, &service, json!({ "content": content }))
        .await
        .assert_ok()
        .json();
    let sealed = answer["sealed"].as_str().unwrap();
    assert!(!sealed.contains("hunter2"));

    let opened: Value = send(&app, &session, &service, json!({ "sealed": sealed }))
        .await
        .assert_ok()
        .json();
    assert_eq!(opened["content"]["compose"], COMPOSE, "to the byte");
    assert_eq!(opened["content"]["path"], "compose.yaml");
    assert_eq!(opened["content"]["compose_opened"], "abc");
    assert_eq!(Service::find_or_fail(service.id).await?.compose, "");

    Ok(())
}

#[laravel::test]
async fn a_draft_opens_for_its_own_service_only(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let [blog, wiki] = [service("Blog").await?, service("Wiki").await?];
    let content = json!({ "service": blog.uuid, "env": "A=1\n", "env_opened": "x" });

    send(&app, &session, &wiki, json!({ "content": content }))
        .await
        .assert_status(422);
    let answer: Value = send(&app, &session, &blog, json!({ "content": content }))
        .await
        .assert_ok()
        .json();

    for sealed in [answer["sealed"].as_str().unwrap(), "not sealed at all"] {
        let refused: Value = send(&app, &session, &wiki, json!({ "sealed": sealed }))
            .await
            .assert_ok()
            .json();
        assert_eq!(refused, json!({ "error": "This draft can't be opened any more." }));
    }

    Ok(())
}

#[laravel::test]
async fn a_locked_session_opens_no_draft(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let service = service("Blog").await?;
    let content = json!({ "service": service.uuid, "env": "A=1" });
    let answer: Value = send(&app, &session, &service, json!({ "content": content }))
        .await
        .assert_ok()
        .json();

    let locked = app
        .post("/login")
        .form([("email", "egor@example.test"), ("password", "correct-horse")])
        .await;
    send(&app, &locked, &service, json!({ "sealed": answer["sealed"] }))
        .await
        .assert_status(403);

    Ok(())
}

#[laravel::test]
async fn a_draft_saved_after_a_deploy_wrote_variables_keeps_them(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let mut service = service("Blog").await?;
    update!(service {
        compose: "services:\n  web:\n    image: nginx\n",
        env: Some("TAG=1\nPORT=80\n")
    })
    .await?;
    let content = json!({
        "service": service.uuid, "env": "TAG=2\nPORT=80\n", "env_opened": crypt::encrypt_string("TAG=1\nPORT=80\n")?,
    });
    let sealed: Value = send(&app, &session, &service, json!({ "content": content }))
        .await
        .assert_ok()
        .json();

    update!(service {
        env: Some("TAG=1\nPORT=80\nADMIN_PASSWORD=x\n")
    })
    .await?;
    let opened: Value = send(&app, &session, &service, json!({ "sealed": sealed["sealed"] }))
        .await
        .assert_ok()
        .json();
    let path = format!("/services/{}", service.uuid);
    app.put(&path)
        .with_cookies_from(&session)
        .from(&path)
        .json(json!({
            "compose": service.compose,
            "env": opened["content"]["env"],
            "env_opened": opened["content"]["env_opened"],
        }))
        .await
        .assert_redirect();

    service.refresh().await?;
    let variables = service.variables();
    assert_eq!((&*variables["TAG"], &*variables["ADMIN_PASSWORD"]), ("2", "x"));

    Ok(())
}
