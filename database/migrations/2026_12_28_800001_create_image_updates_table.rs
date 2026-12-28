use laravel::db::Transaction;

/// What a registry said about the image of each Compose service that wants newer ones, and which
/// of them did not work.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_table("image_updates").await? {
        tx.schema()
            .create("image_updates", |table| {
                table.id();
                table.foreign_id("service_id").constrained().cascade_on_delete();
                table.string("compose_service").length(128);
                table.string("image").length(500);
                table.string("state");
                table.string("found_digest").length(100).nullable();
                table.string("found_version").length(128).nullable();
                table.string("detail").length(500).nullable();
                table.timestamp("checked_at").nullable();
                table.string("failed_digest").length(100).nullable();
                table.string("failed_version").length(128).nullable();
                table.timestamp("tried_at").nullable();
                table.timestamps();
                table.unique(["service_id", "compose_service"]);
            })
            .await?;
    }

    Ok(())
}
