use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("dns_providers", |table| {
            table.id();
            table.string("name");
            table.string("kind");
            table.text("token");
            table.timestamps();
        })
        .await
}
