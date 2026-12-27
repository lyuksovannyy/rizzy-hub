//! Saving the two texts of a service page: nothing is lost that the person did not change.

use app::models::{Project, Service, User};
use laravel::crypt;
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

const COMPOSE: &str = "services:\n  web:\n    image: docker.io/library/nginx:1.27";
const EDITED: &str = "services:\n  web:\n    image: docker.io/library/nginx:1.28";
const ENV: &str = "# kept\nTAG=1.27\nPASSWORD='a=b'\n";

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

async fn service() -> laravel::Result<Service> {
    let project = create!(Project { name: "Lab" }).await?;

    create!(Service {
        project: &project,
        name: "Blog",
        app_name: "blog-abc123",
        compose: COMPOSE,
        env: Some(ENV),
    })
    .await
}

async fn save(
    app: &Application,
    session: &TestResponse,
    service: &Service,
    fields: &[(&'static str, &str)],
) -> TestResponse {
    let path = format!("/services/{}", service.uuid);

    app.put(&path)
        .with_cookies_from(session)
        .from(&path)
        .form(
            fields
                .iter()
                .map(|(name, value)| (*name, (*value).to_owned()))
                .collect::<Vec<_>>(),
        )
        .await
}

fn env_of(service: &Service) -> Option<&str> {
    service.env.as_deref().map(String::as_str)
}

#[laravel::test]
async fn a_save_without_the_environment_changes_no_variable(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let mut service = service().await?;
    let opened = crypt::encrypt_string(ENV)?;

    // Also when the page still says what it was opened with, which used to read as "all deleted".
    for fields in [
        vec![("compose", EDITED)],
        vec![("compose", COMPOSE), ("env_opened", opened.as_str())],
    ] {
        save(&app, &session, &service, &fields)
            .await
            .assert_redirect()
            .assert_valid(&[]);

        service.refresh().await?;
        assert_eq!(service.compose, fields[0].1);
        assert_eq!(env_of(&service), Some(ENV));
    }

    Ok(())
}

#[laravel::test]
async fn an_environment_sent_empty_is_cleared(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let mut service = service().await?;
    let opened = crypt::encrypt_string(ENV)?;

    save(
        &app,
        &session,
        &service,
        &[("compose", COMPOSE), ("env", ""), ("env_opened", &opened)],
    )
    .await
    .assert_redirect()
    .assert_valid(&[]);

    service.refresh().await?;
    assert_eq!(env_of(&service), None);

    Ok(())
}

#[laravel::test]
async fn a_compose_file_that_changed_since_it_was_opened_is_not_overwritten(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let mut service = service().await?;
    let opened = service.compose_version();
    let mine = EDITED.replace("1.28", "1.29");

    // Somebody else saves first.
    save(
        &app,
        &session,
        &service,
        &[("compose", EDITED), ("compose_opened", &opened)],
    )
    .await
    .assert_redirect()
    .assert_valid(&[]);
    let stale = [
        ("compose", mine.as_str()),
        ("compose_opened", &opened),
        ("env", "TAG=2"),
    ];
    save(&app, &session, &service, &stale)
        .await
        .assert_redirect_back_with_errors(&["compose"]);

    service.refresh().await?;
    assert_eq!(service.compose, EDITED);
    assert_eq!(env_of(&service), Some(ENV), "a refused save stores neither text");

    // "Save mine" sends the newest version.
    let newest = service.compose_version();
    save(
        &app,
        &session,
        &service,
        &[("compose", &mine), ("compose_opened", &newest)],
    )
    .await
    .assert_redirect()
    .assert_valid(&[]);
    service.refresh().await?;
    assert_eq!(service.compose, mine);

    Ok(())
}

#[laravel::test]
async fn a_save_that_leaves_the_saved_compose_file_as_it_is_is_never_stale(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let mut service = service().await?;

    let opened = service.compose_version();
    let fields = [("compose", EDITED), ("env", "TAG=1.28"), ("compose_opened", &opened)];

    // The same save again, after its first answer was lost on the way.
    for _ in 0..2 {
        save(&app, &session, &service, &fields)
            .await
            .assert_redirect()
            .assert_valid(&[]);
    }

    service.refresh().await?;
    assert_eq!(service.compose, EDITED);
    assert_eq!(service.variables()["TAG"], "1.28");

    Ok(())
}

#[laravel::test]
async fn a_compose_file_is_not_emptied_by_a_save(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let service = service().await?;

    save(&app, &session, &service, &[("compose", ""), ("env", "TAG=2")])
        .await
        .assert_redirect_back_with_errors(&["compose"]);

    let kept = Service::find_or_fail(service.id).await?;
    assert_eq!(kept.compose, COMPOSE);
    assert_eq!(env_of(&kept), Some(ENV));

    Ok(())
}
