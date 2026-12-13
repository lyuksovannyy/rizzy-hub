use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("users", |table| {
            // Empty means the default layout.
            table.json("home_widgets").default("[]");
            table.text("home_note").nullable();
        })
        .await
}
