use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_table("outposts").await? {
        tx.schema()
            .create("outposts", |table| {
                table.id();
                table.uuid("uuid").unique();
                table.foreign_id("service_id").unique().constrained().cascade_on_delete();
                // One per server at most: a proxy asks the one beside it...
                table.foreign_id("server_id").unique().constrained().cascade_on_delete();
                table
                    .foreign_id("authentik_id")
                    .references("services")
                    .cascade_on_delete();
                table.string("state");
                table.string("version").nullable();
                table.string("address").nullable();
                table.big_integer("address_revision").default(0);
                table.timestamp("leaves_until").nullable();
                table.timestamp("answered_at").nullable();
                table.big_integer("misses").default(0);
                table.timestamp("alerted_at").nullable();
                table.timestamps();
            })
            .await?;
    }

    Ok(())
}
