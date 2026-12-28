//! Taking a Garage off its server, over a stand-in for `ssh`.

mod fake_ssh;

use app::models::{HubBackup, RecoveryKey, S3Destination, Server, User};
use fake_ssh::FakeServer;
use laravel::model::create;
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

async fn destination(server: &Server, region: &str) -> laravel::Result<S3Destination> {
    create!(S3Destination {
        name: "s3 on nas",
        endpoint: format!("http://{}:3900", server.host),
        region,
        bucket: "backups",
        access_key: "GK1",
        secret_key: "secret",
        server_id: Some(server.id),
    })
    .await
}

#[laravel::test]
async fn a_garage_is_uninstalled_with_its_destination(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let nas = FakeServer::new("garage-nas.test");
    let server = create!(Server {
        name: "nas",
        host: &nas.host,
        username: "podman",
        public_key: "",
    })
    .await?;
    let garage = destination(&server, "garage").await?;
    let other = destination(&server, "us-east-1").await?;
    let uninstall = |uuid: String, data: &'static str| {
        app.delete(format!("/apps/garage/installs/{uuid}"))
            .with_cookies_from(&session)
            .from("/apps/garage")
            .form([("data", data)])
    };

    uninstall(other.uuid.to_string(), "0")
        .await
        .assert_redirect_back_with_errors(&["server"]);
    assert_eq!(nas.commands(), "", "only a Garage is touched");

    nas.goes_down();
    uninstall(garage.uuid.to_string(), "0")
        .await
        .assert_invalid_messages(&[("server", "No route to host")]);
    app.assert_database_count("s3_destinations", 2).await;

    nas.comes_back();
    uninstall(garage.uuid.to_string(), "0")
        .await
        .assert_redirect_to("/apps/garage");
    assert!(nas.commands().contains("'GK1' 'keep'"), "{}", nas.commands());
    assert!(S3Destination::find(garage.id).await?.is_none());
    assert!(S3Destination::find(other.id).await?.is_some());

    let garage = destination(&server, "garage").await?;
    create!(HubBackup {
        recovery_key: &create!(RecoveryKey { recipient: "age1abc" }).await?,
        status: "succeeded",
        key: "rizzy-hub-self/one",
        stored_on: Some(garage.name.clone()),
    })
    .await?;
    S3Destination::find_or_fail(other.id).await?.delete().await?;
    let page = app.get("/apps/garage").with_cookies_from(&session).await;
    page.assert_ok()
        .assert_inertia()
        .equals("app.installs.0.only_copies", 1);
    uninstall(garage.uuid.to_string(), "1")
        .await
        .assert_redirect_to("/apps/garage");
    assert!(nas.commands().contains("'GK1' 'delete'"), "{}", nas.commands());

    Ok(())
}
