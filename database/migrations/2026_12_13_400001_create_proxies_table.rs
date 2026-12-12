use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("proxies", |table| {
            table.id();
            // One proxy per server. A server with a proxy can't be removed.
            table.foreign_id("server_id").unique().constrained();
            table.string("acme_email").nullable();
            table.string("status").default("new");
            table.text("status_detail").nullable();
            table.timestamp("synced_at").nullable();
            table.timestamps();
        })
        .await
}
