use std::collections::BTreeMap;

use laravel::db::{self, Transaction, col, values};

/// What a deploy ran that the hub kept no file of, as far as it can be told: the file its service has now.
/// Written down here because that one changes with the next save, while what runs, and which ports it
/// holds, does not. In columns of their own: a rollback has to know a file, not to presume it.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    for name in ["presumed_compose", "presumed_env"] {
        if !tx.schema().has_column("deployments", name).await? {
            tx.schema()
                .alter("deployments", |table| {
                    table.long_text(name).nullable();
                })
                .await?;
        }
    }

    let good: Vec<(u64, u64)> = db::table("deployments")
        .select(["service_id", "id"])
        .filter(col("action").eq("deploy"))
        .filter(col("status").eq("succeeded"))
        .order_by(col("id").asc())
        .get()
        .await?;
    let last: BTreeMap<u64, u64> = good.into_iter().collect();
    for (service_id, id) in last {
        let saved: Option<(String, Option<String>)> = db::table("services")
            .select(["compose", "env"])
            .filter(col("id").eq(service_id))
            .first()
            .await?;
        let Some((compose, env)) = saved else {
            continue;
        };
        // Both encrypted alike, so the variables are copied as they are.
        db::table("deployments")
            .filter(col("id").eq(id))
            .filter(col("compose").is_null())
            .filter(col("presumed_compose").is_null())
            .update(values! { presumed_compose: compose, presumed_env: env })
            .await?;
    }

    Ok(())
}
