use laravel::db::Transaction;

/// Which of a deployment's images left its machine, so the cleanup goes on looking for the others.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_column("deployments", "gone_images").await? {
        tx.schema()
            .alter("deployments", |table| {
                table.json("gone_images").nullable();
            })
            .await?;
    }

    Ok(())
}
