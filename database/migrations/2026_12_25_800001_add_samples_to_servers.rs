use laravel::db::Transaction;

/// Each step checks before it runs: MariaDB commits every DDL statement on its own, so a
/// half-finished run has to be safe to repeat.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    for column in [
        "cpu_percent",
        "memory_used_bytes",
        "memory_total_bytes",
        "disk_used_bytes",
        "disk_total_bytes",
    ] {
        if !tx.schema().has_column("servers", column).await? {
            tx.schema()
                .alter("servers", |table| {
                    table.big_integer(column).nullable();
                })
                .await?;
        }
    }
    if !tx.schema().has_column("servers", "sampled_at").await? {
        tx.schema()
            .alter("servers", |table| {
                table.timestamp("sampled_at").nullable();
            })
            .await?;
    }
    if !tx.schema().has_column("servers", "sample_error").await? {
        tx.schema()
            .alter("servers", |table| {
                table.text("sample_error").nullable();
            })
            .await?;
    }

    Ok(())
}
