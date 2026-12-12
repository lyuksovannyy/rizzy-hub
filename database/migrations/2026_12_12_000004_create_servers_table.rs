use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("servers", |table| {
            table.id();
            table.string("name");
            table.string("host");
            table.integer("port").default(22);
            table.string("username");
            table.text("public_key");
            table.string("status").default("new");
            table.long_text("preflight").nullable();
            table.timestamp("checked_at").nullable();
            table.timestamps();
        })
        .await
}
