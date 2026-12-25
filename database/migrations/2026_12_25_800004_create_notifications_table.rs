use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_table("notifications").await? {
        tx.schema()
            .create("notifications", |table| {
                table.id();
                table.uuid("uuid");
                table.string("kind");
                table.string("status");
                table.string("title");
                table.text("body").nullable();
                table.string("path").nullable();
                table.timestamp("created_at");
            })
            .await?;
    }
    if !tx.schema().has_unique("notifications", ["uuid"]).await? {
        tx.schema()
            .alter("notifications", |table| {
                table.unique("uuid");
            })
            .await?;
    }

    Ok(())
}
