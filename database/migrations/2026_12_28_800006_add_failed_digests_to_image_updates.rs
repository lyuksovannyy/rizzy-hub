use laravel::db::Transaction;

/// All the digests of the image that did not work, because its machine can know it by several. They
/// take the place of `failed_digest`, which stays empty from here on.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_column("image_updates", "failed_digests").await? {
        tx.schema()
            .alter("image_updates", |table| {
                table.json("failed_digests").nullable();
            })
            .await?;
    }
    tx.query(
        "UPDATE image_updates SET failed_digests = REPLACE('[\"DIGEST\"]', 'DIGEST', failed_digest), \
         failed_digest = NULL WHERE failed_digest IS NOT NULL",
    )
    .statement()
    .await?;

    Ok(())
}
