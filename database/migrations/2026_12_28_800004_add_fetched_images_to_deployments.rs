use laravel::db::Transaction;

/// The images a deploy brought to its machine, for the cleanup when it fails.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_column("deployments", "fetched_images").await? {
        tx.schema()
            .alter("deployments", |table| {
                table.json("fetched_images").nullable();
            })
            .await?;
    }

    Ok(())
}
