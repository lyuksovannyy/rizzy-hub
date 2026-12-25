use laravel::db::{self, Transaction, col, values};
use laravel::str;

/// Catalog apps limited to one per hub, by the image that marks them.
const ONE_PER_HUB: [(&str, &str, &str); 3] = [
    ("grafana", "grafana/grafana", "instance"),
    ("forgejo", "forgejo/forgejo", "instance"),
    ("authentik", "goauthentik/server", "core"),
];

/// Which services the hub installed from its catalog. Every step can run twice: MariaDB commits
/// each DDL statement on its own.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_table("app_installs").await? {
        tx.schema()
            .create("app_installs", |table| {
                table.id();
                table.uuid("uuid").unique();
                table.string("app_key");
                table.string("role");
                table.foreign_id("service_id").unique().constrained().cascade_on_delete();
                table
                    .foreign_id("parent_id")
                    .nullable()
                    .references("app_installs")
                    .null_on_delete();
                table.string("singleton_key").nullable();
                table.timestamps();
            })
            .await?;
    }
    if !tx.schema().has_unique("app_installs", ["singleton_key"]).await? {
        tx.schema()
            .alter("app_installs", |table| {
                table.unique("singleton_key");
            })
            .await?;
    }

    // The oldest install of each app takes the key. A second one, or one written by hand (without
    // the catalog's BIND_IP), gets no row: the hub finds it by its image...
    for (app, image, role) in ONE_PER_HUB {
        if db::table("app_installs").filter(col("app_key").eq(app)).exists().await? {
            continue;
        }
        let oldest: Vec<u64> = db::table("services")
            .filter(col("compose").contains(image))
            .filter(col("compose").contains("${BIND_IP}"))
            .order_by(col("id").asc())
            .limit(1)
            .pluck("id")
            .await?;
        for service_id in oldest {
            record(app, role, service_id, Some(app)).await?;
        }
    }

    let recorded: Vec<u64> = db::table("app_installs").pluck("service_id").await?;
    let agents: Vec<u64> = db::table("agent_instances").pluck("service_id").await?;
    for service_id in agents.into_iter().filter(|id| !recorded.contains(id)) {
        record("t3code", "instance", service_id, None).await?;
    }

    Ok(())
}

async fn record(app: &str, role: &str, service_id: u64, singleton_key: Option<&str>) -> laravel::Result<()> {
    let now = laravel::time::Timestamp::now();
    db::table("app_installs")
        .insert(values! {
            uuid: str::uuid7(),
            app_key: app,
            role: role,
            service_id: service_id,
            singleton_key: singleton_key,
            created_at: now,
            updated_at: now,
        })
        .await?;

    Ok(())
}
