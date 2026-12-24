use laravel::db::Transaction;

/// What the history lists show. Each step checks before it runs: MariaDB commits every DDL
/// statement on its own, so a half-finished run has to be safe to repeat.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    for table in ["deployments", "hub_backups"] {
        crate::support::public_ids::add(tx, table).await?;
    }

    if !tx.schema().has_column("deployments", "trigger").await? {
        tx.schema()
            .alter("deployments", |t| {
                t.string("trigger").nullable();
            })
            .await?;
    }
    for table in ["database_backups", "hub_backups"] {
        if !tx.schema().has_column(table, "missed").await? {
            tx.schema()
                .alter(table, |t| {
                    t.text("missed").nullable();
                })
                .await?;
        }
    }

    Ok(())
}
