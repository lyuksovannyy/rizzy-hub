use laravel::db::Transaction;

/// Whoever is pushing a proxy's routes to its server right now, and its last sign of life: one
/// push at a time, whichever hub process it runs in.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_column("proxies", "pusher").await? {
        tx.schema()
            .alter("proxies", |table| {
                table.string("pusher").nullable();
            })
            .await?;
    }
    if !tx.schema().has_column("proxies", "pusher_seen_at").await? {
        tx.schema()
            .alter("proxies", |table| {
                table.timestamp("pusher_seen_at").nullable();
            })
            .await?;
    }

    Ok(())
}
