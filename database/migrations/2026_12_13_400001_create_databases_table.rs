use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("databases", |table| {
            table.id();
            table.foreign_id("project_id").constrained().cascade_on_delete();
            // Null means the machine the hub runs on, as for services.
            table.foreign_id("server_id").nullable().constrained();
            // Set when the database was found in this service's Compose file rather than started by the hub.
            table.foreign_id("service_id").nullable().constrained().cascade_on_delete();
            table.string("name");
            table.string("engine");
            table.string("version").nullable();
            table.string("container").unique();
            table.integer("port").default(0);
            table.string("database_name").nullable();
            table.string("username").nullable();
            table.text("password").nullable();
            table.text("root_password").nullable();
            table.string("status").default("new");
            table.text("log").nullable();
            // The hub process running the current operation, as for deployments.
            table.string("runner").nullable();
            table.timestamps();

            table.unique(["project_id", "name"]);
        })
        .await
}
