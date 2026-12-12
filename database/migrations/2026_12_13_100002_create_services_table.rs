use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("services", |table| {
            table.id();
            table.foreign_id("project_id").constrained().cascade_on_delete();
            // Null means the machine the hub runs on. A server with services can't be removed.
            table.foreign_id("server_id").nullable().constrained();
            table.string("name");
            table.string("app_name").unique();
            table.long_text("compose");
            table.text("env").nullable();
            table.string("status").default("new");
            table.timestamps();
        })
        .await
}
