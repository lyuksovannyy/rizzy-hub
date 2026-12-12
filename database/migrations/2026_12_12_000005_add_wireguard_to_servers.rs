use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("servers", |table| {
            table.string("wg_address").nullable().unique();
            table.string("wg_public_key").nullable();
            table.boolean("wg_gateway").default(false);
            table.string("wg_endpoint").nullable();
        })
        .await
}
