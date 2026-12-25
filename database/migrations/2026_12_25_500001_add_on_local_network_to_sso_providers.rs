use laravel::db::Transaction;

/// Whether the issuer was on a local network when it was saved; empty until that is known.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_column("sso_providers", "on_local_network").await? {
        tx.schema()
            .alter("sso_providers", |table| {
                table.boolean("on_local_network").nullable();
            })
            .await?;
    }

    Ok(())
}
