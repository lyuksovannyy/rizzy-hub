use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("agent_instances", |table| {
            table.id();
            // One T3 Code per server; it goes with its server and with its service.
            table.foreign_id("server_id").unique().constrained().cascade_on_delete();
            table.foreign_id("service_id").unique().constrained().cascade_on_delete();
            table.boolean("main").default(false);
            table.text("pairing").nullable();
            table.timestamp("paired_at").nullable();
            table.timestamps();
        })
        .await?;

    tx.schema()
        .alter("users", |table| {
            table.drop_column("t3_token");
        })
        .await
}
