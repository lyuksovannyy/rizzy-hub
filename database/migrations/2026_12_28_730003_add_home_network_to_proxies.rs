use laravel::db::Transaction;

/// The name of the home network a proxy is in, for homes that use the same addresses. Null goes by
/// the addresses alone.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_column("proxies", "home_network").await? {
        tx.schema()
            .alter("proxies", |table| {
                table.string("home_network").nullable();
            })
            .await?;
    }

    Ok(())
}
