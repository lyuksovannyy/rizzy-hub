use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("service_domains", |table| {
            // public, lan or internal (WireGuard only).
            table.string("scope").default("public");
        })
        .await
}
