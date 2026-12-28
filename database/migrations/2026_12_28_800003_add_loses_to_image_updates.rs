use laravel::db::Transaction;

/// Where a container keeps data that an update deletes, because its volume has no name.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_column("image_updates", "loses").await? {
        tx.schema()
            .alter("image_updates", |table| {
                table.string("loses").length(500).nullable();
            })
            .await?;
    }

    Ok(())
}
