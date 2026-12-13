use laravel::db::{self, Transaction, col, values};
use laravel::str;

/// Adds a unique, required `uuid` to `table` and fills it in for the rows already there.
/// Each step checks before it runs: MariaDB commits every DDL statement on its own, so a
/// half-finished run has to be safe to repeat...
pub async fn add(tx: &mut Transaction<'_>, table: &str) -> laravel::Result<()> {
    if !tx.schema().has_column(table, "uuid").await? {
        tx.schema()
            .alter(table, |t| {
                t.uuid("uuid").nullable();
            })
            .await?;
    }

    let missing: Vec<u64> = db::table(table).filter(col("uuid").is_null()).pluck("id").await?;
    for id in missing {
        db::table(table)
            .filter(col("id").eq(id))
            .update(values! { uuid: str::uuid7() })
            .await?;
    }

    if !tx.schema().has_unique(table, ["uuid"]).await? {
        tx.schema()
            .alter(table, |t| {
                t.uuid("uuid").change();
                t.unique("uuid");
            })
            .await?;
    }

    Ok(())
}
