use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("services", |table| {
            // Chosen once and never derived again, so renaming keeps every link working.
            table.string("internal_host").nullable().unique();
        })
        .await
}
