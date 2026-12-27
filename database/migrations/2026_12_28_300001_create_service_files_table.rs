use laravel::db::Transaction;

/// Files a service uses in place of its repository's.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_table("service_files").await? {
        tx.schema()
            .create("service_files", |table| {
                table.id();
                table.uuid("uuid").unique();
                table.foreign_id("service_id").constrained().cascade_on_delete();
                table.string("path").length(300);
                table.long_text("content");
                table.string("base_hash").length(64).nullable();
                table.timestamps();
                table.unique(["service_id", "path"]);
            })
            .await?;
    }

    Ok(())
}
