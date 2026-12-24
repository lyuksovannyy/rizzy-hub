use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_column("sso_providers", "required_since").await? {
        tx.schema()
            .alter("sso_providers", |table| {
                table.timestamp("required_since").nullable();
            })
            .await?;
    }

    Ok(())
}
