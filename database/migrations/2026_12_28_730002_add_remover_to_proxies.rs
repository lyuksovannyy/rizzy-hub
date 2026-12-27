use laravel::db::Transaction;

/// Whoever is removing a proxy right now, and its last sign of life, so that nothing new goes to a
/// proxy whose names are moving away.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_column("proxies", "remover").await? {
        tx.schema()
            .alter("proxies", |table| {
                table.string("remover").nullable();
            })
            .await?;
    }
    if !tx.schema().has_column("proxies", "remover_seen_at").await? {
        tx.schema()
            .alter("proxies", |table| {
                table.timestamp("remover_seen_at").nullable();
            })
            .await?;
    }

    Ok(())
}
