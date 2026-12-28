use laravel::db::Transaction;

/// Since when a schedule is what it is, and since when a workload runs: a night from before
/// either is no missed one. Empty for whatever was there before, which then goes by what else is
/// known. Each column checks for itself: MariaDB commits every DDL statement on its own, so a
/// half-finished run has to be safe to repeat.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    for (table, column) in [
        ("projects", "backup_planned_at"),
        ("services", "backup_planned_at"),
        ("services", "running_since"),
        ("databases", "backup_planned_at"),
        ("databases", "running_since"),
    ] {
        if !tx.schema().has_column(table, column).await? {
            tx.schema()
                .alter(table, |t| {
                    t.timestamp(column).nullable();
                })
                .await?;
        }
    }

    Ok(())
}
