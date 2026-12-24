use laravel::db::Transaction;

/// Every table with rows a hub process works on. Each step checks before it runs: MariaDB
/// commits every DDL statement on its own, so a half-finished run has to be safe to repeat.
const TABLES: [&str; 5] = [
    "deployments",
    "databases",
    "backups",
    "database_backups",
    "hub_backups",
];

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    for table in TABLES {
        if !tx.schema().has_column(table, "runner").await? {
            tx.schema()
                .alter(table, |t| {
                    t.string("runner").nullable();
                })
                .await?;
        }
        if !tx.schema().has_column(table, "heartbeat_at").await? {
            tx.schema()
                .alter(table, |t| {
                    t.timestamp("heartbeat_at").nullable();
                })
                .await?;
        }
    }

    Ok(())
}
