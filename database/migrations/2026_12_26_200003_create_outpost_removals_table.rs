use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_table("outpost_removals").await? {
        tx.schema()
            .create("outpost_removals", |table| {
                table.id();
                table.uuid("outpost_uuid").unique();
                // Without its Authentik there is nothing left to delete it from...
                table
                    .foreign_id("authentik_id")
                    .references("services")
                    .cascade_on_delete();
                table.timestamps();
            })
            .await?;
    }

    Ok(())
}
