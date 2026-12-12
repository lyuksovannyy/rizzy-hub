use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("s3_destinations", |table| {
            table.id();
            table.string("name");
            table.string("endpoint");
            table.string("region").default("us-east-1");
            table.string("bucket");
            table.string("access_key");
            table.text("secret_key");
            table.boolean("path_style").default(true);
            table.integer("priority").default(0);
            table.foreign_id("server_id").nullable().references("servers").null_on_delete();
            table.string("status").default("new");
            table.text("status_detail").nullable();
            table.timestamp("checked_at").nullable();
            table.timestamps();
        })
        .await
}
