use laravel::db::{self, Transaction, col, values};

/// Which outpost was seen asking a guarded domain's visitors to sign in, and until when a domain
/// that just got its first guard may stay open for lack of one. The guards there are were asked
/// for long ago, so their Authentik counts as seen.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_column("service_domains", "open_until").await? {
        tx.schema()
            .alter("service_domains", |table| {
                table.timestamp("open_until").nullable();
            })
            .await?;
    }
    if tx.schema().has_column("service_domains", "guarded_by_id").await? {
        return Ok(());
    }

    tx.schema()
        .alter("service_domains", |table| {
            table
                .foreign_id("guarded_by_id")
                .nullable()
                .references("services")
                .null_on_delete();
        })
        .await?;
    let guarded: Vec<(u64, u64)> = db::table("service_domains")
        .select(["id", "authentik_id"])
        .filter(!col("authentik_id").is_null())
        .get()
        .await?;
    for (id, authentik_id) in guarded {
        db::table("service_domains")
            .filter(col("id").eq(id))
            .update(values! { guarded_by_id: authentik_id })
            .await?;
    }

    Ok(())
}
