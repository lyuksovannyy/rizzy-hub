use laravel::db::Transaction;

/// The images of a Compose service that somebody went back from.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_column("image_updates", "rolled_back").await? {
        tx.schema()
            .alter("image_updates", |table| {
                table.json("rolled_back").nullable();
            })
            .await?;
    }

    Ok(())
}
