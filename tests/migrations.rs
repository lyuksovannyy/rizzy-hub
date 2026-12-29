use app::models::{AppInstall, Deployment, InstallRole, Maintenance, Project, Service};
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

/// Three projects called "Apps" from before the rename: somebody's own, one with T3 Code in it, and
/// the one the hub installed Grafana into.
async fn only_the_project_of_installed_apps_is_renamed(app: &Application) -> laravel::Result<()> {
    let project_with = async |name: &str, app_key: Option<&str>| {
        let project = create!(Project { name: "Apps" }).await?;
        let service = create!(Service {
            project: &project,
            name,
            app_name: Service::app_name_for(name),
            compose: "services: {}\n",
        })
        .await?;
        if let Some(app_key) = app_key {
            create!(AppInstall {
                service: &service,
                app_key,
                role: InstallRole::Instance,
                singleton_key: Some(app_key),
            })
            .await?;
        }
        Ok::<_, laravel::Error>(project)
    };
    let rename = async || {
        let forgotten = db::table("migrations")
            .filter(col("migration").like("2026_12_29_600001%"))
            .delete()
            .await?;
        assert_eq!(forgotten, 1);
        app.command("migrate --force").await.assert_successful();
        Ok::<_, laravel::Error>(())
    };
    let read = async |project: &Project| Project::find_or_fail(project.id).await;

    let own = project_with("Wiki", None).await?;
    let agents = project_with("T3 Code", Some("t3code")).await?;
    let installed = project_with("Grafana", Some("grafana")).await?;
    // Twice: the second run finds nothing left to do.
    for _ in 0..2 {
        rename().await?;
        assert_eq!(read(&own).await?.name, "Apps");
        assert_eq!(read(&agents).await?.name, "Apps");
        let renamed = read(&installed).await?;
        assert_eq!(renamed.name, "Installed apps");
        assert_eq!(
            (renamed.uuid, renamed.updated_at),
            (installed.uuid, installed.updated_at)
        );
    }

    // With that name taken, nothing is merged and no second one is made.
    let another = project_with("Forgejo", Some("forgejo")).await?;
    rename().await?;
    assert_eq!(read(&another).await?.name, "Apps");
    assert_eq!(another.services().count().await?, 1);
    let taken = Project::query()
        .filter(Project::name.eq("Installed apps"))
        .count()
        .await?;
    assert_eq!(taken, 1);

    Ok(())
}

#[laravel::test]
async fn the_project_of_installed_apps_gets_its_new_name(app: Application) -> laravel::Result<()> {
    only_the_project_of_installed_apps_is_renamed(&app).await
}

/// Takes a hub back to before the hub kept what a deploy ran, and updates it.
async fn the_file_of_an_old_deploy_is_written_down(app: &Application) -> laravel::Result<()> {
    let project = create!(Project { name: "Old" }).await?;
    let service = create!(Service {
        project: &project,
        name: "Notes",
        app_name: Service::app_name_for("Notes"),
        compose: "services: {}\n",
        env: Some("PORT=8090\n"),
    })
    .await?;
    let deployed = async |status: &str, compose: Option<&str>| {
        create!(Deployment {
            service: &service,
            action: "deploy",
            status,
            compose,
        })
        .await
    };
    let first = deployed("succeeded", None).await?;
    let last = deployed("succeeded", None).await?;
    let failed = deployed("failed", None).await?;
    let connection = db::default_connection()?;
    connection
        .schema()
        .alter("deployments", |t| {
            t.drop_column(["presumed_compose", "presumed_env"]);
        })
        .await?;
    let forgotten = db::table("migrations")
        .filter(col("migration").like("2026_12_29_600002%"))
        .delete()
        .await?;
    assert_eq!(forgotten, 1);
    app.command("migrate --force").await.assert_successful();

    let read = async |deployment: &Deployment| Deployment::find_or_fail(deployment.id).await;
    let known = read(&last).await?;
    assert_eq!(known.presumed_compose.as_deref(), Some("services: {}\n"));
    assert_eq!(known.presumed_env.as_deref().map(String::as_str), Some("PORT=8090\n"));
    assert_eq!((known.compose, known.updated_at), (None, last.updated_at));
    for other in [first, failed] {
        assert_eq!(read(&other).await?.presumed_compose, None);
    }

    Ok(())
}

#[laravel::test]
async fn an_update_writes_down_what_an_old_deploy_ran(app: Application) -> laravel::Result<()> {
    the_file_of_an_old_deploy_is_written_down(&app).await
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

    updated_twice(&app).await?;
    only_the_project_of_installed_apps_is_renamed(&app).await?;
    the_file_of_an_old_deploy_is_written_down(&app).await
}
