use app::models::{Maintenance, Project, Service};
use laravel::db::{self, col, values};
use laravel::model::create;
use laravel::testing::prelude::*;

/// What this round added, by table.
const ADDED: [(&str, &[&str]); 5] = [
    ("projects", &["icon", "color", "summary"]),
    (
        "services",
        &["icon", "color", "summary", "git_url", "repository_compose"],
    ),
    ("servers", &["icon", "color"]),
    ("deployments", &["containers", "held", "updated_images"]),
    ("service_domains", &["container_port"]),
];

async fn migrate_again(app: &Application) -> laravel::Result<()> {
    let forgotten = db::table("migrations")
        .filter(col("migration").like("2026_12_28_1000%"))
        .delete()
        .await?;
    assert_eq!(forgotten, 5);
    app.command("migrate --force").await.assert_successful();

    Ok(())
}

/// Takes a hub back to before the round, with a hand-written service and one from Git, and
/// migrates it twice.
async fn updated_twice(app: &Application) -> laravel::Result<()> {
    let project = create!(Project { name: "Lab" }).await?;
    let service = async |name: &str, repository: Option<&str>| {
        create!(Service {
            project: &project,
            name,
            app_name: Service::app_name_for(name),
            compose: "services: {}\n",
            repository,
        })
        .await
    };
    let by_hand = service("Wiki", None).await?;
    let from_git = service("Blog", Some("egor/blog")).await?;

    let connection = db::default_connection()?;
    for (table, columns) in ADDED {
        connection
            .schema()
            .alter(table, |t| {
                t.drop_column(columns);
            })
            .await?;
    }
    connection.schema().drop("maintenance").await?;

    migrate_again(app).await?;
    for (table, columns) in ADDED {
        assert!(connection.schema().has_columns(table, columns).await?, "{table}");
    }
    let read = async |service: &Service| Service::find_or_fail(service.id).await;
    assert_eq!(read(&by_hand).await?.repository_compose, None);
    let fetched = read(&from_git).await?;
    assert_eq!(fetched.repository_compose.as_deref(), Some("services: {}\n"));
    assert_eq!(fetched.updated_at, from_git.updated_at);

    let kept = Maintenance::current().await?;
    assert_eq!(
        (kept.cleanup_enabled, kept.cleanup_hour, kept.kept_versions),
        (true, 5, 2)
    );
    assert_eq!((kept.cleanup_leftovers, kept.cleanup_untagged), (true, false));
    assert_eq!((kept.cleanup_untagged_days, kept.updates_hour), (7, 4));

    // By the second time somebody has overridden the file and chosen an hour.
    db::table("services")
        .filter(col("id").eq(from_git.id))
        .update(values! { compose: "services: { mine: {} }\n" })
        .await?;
    db::table("maintenance").update(values! { cleanup_hour: 2 }).await?;
    migrate_again(app).await?;
    let overridden = read(&from_git).await?;
    assert_eq!(overridden.compose, "services: { mine: {} }\n");
    assert_eq!(overridden.repository_compose.as_deref(), Some("services: {}\n"));
    assert_eq!(db::table("maintenance").count().await?, 1);
    assert_eq!(Maintenance::current().await?.cleanup_hour, 2);

    Ok(())
}

#[laravel::test]
async fn an_update_can_be_repeated(app: Application) -> laravel::Result<()> {
    updated_twice(&app).await
}

fn app_on_mariadb() -> Application {
    let url = std::env::var("RIZZY_TEST_MARIADB").expect("RIZZY_TEST_MARIADB is mariadb://user:password@host:port/db");

    app::testing::without_refresh()
        .with_envs([("DB_CONNECTION", "mariadb"), ("DATABASE_URL", &url)])
        .create()
}

/// Needs an empty database: `RIZZY_TEST_MARIADB=mariadb://… cargo test --test migrations -- --ignored`.
#[laravel::test(app = app_on_mariadb)]
#[ignore = "needs a MariaDB"]
async fn an_update_can_be_repeated_on_mariadb(app: Application) -> laravel::Result<()> {
    app.command("migrate --force").await.assert_successful();

    updated_twice(&app).await
}
