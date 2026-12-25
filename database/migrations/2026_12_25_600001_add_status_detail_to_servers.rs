use laravel::db::Transaction;

/// Why the last check could not reach the server; empty once one does.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_column("servers", "status_detail").await? {
        tx.schema()
            .alter("servers", |table| {
                table.text("status_detail").nullable();
            })
            .await?;
    }

    Ok(())
}
