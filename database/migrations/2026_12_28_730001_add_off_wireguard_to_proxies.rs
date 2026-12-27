use laravel::db::Transaction;

/// The raw LAN ports a proxy doesn't hold on its WireGuard address. Null is none known.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_column("proxies", "off_wireguard").await? {
        tx.schema()
            .alter("proxies", |t| {
                t.json("off_wireguard").nullable();
            })
            .await?;
    }

    Ok(())
}
