use laravel::db::Transaction;

/// What each proxy's server was told about guarded domains. Null for the proxies that exist:
/// nobody wrote down what they took, so the hub tells them again within a minute.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_column("proxies", "guards").await? {
        tx.schema()
            .alter("proxies", |table| {
                table.json("guards").nullable();
            })
            .await?;
    }
    if !tx
        .schema()
        .has_column("authentik_setups", "outpost_leaves_until")
        .await?
    {
        tx.schema()
            .alter("authentik_setups", |table| {
                table.timestamp("outpost_leaves_until").nullable();
            })
            .await?;
    }

    Ok(())
}
