use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // Compose services the user told the hub to stop managing as databases, so saving the
    // file doesn't adopt them again.
    tx.schema()
        .alter("services", |table| {
            table.json("unmanaged_databases").default("[]");
        })
        .await
}
