use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_column("users", "notifications_read").await? {
        tx.schema()
            .alter("users", |table| {
                table.foreign_id("notifications_read").nullable();
            })
            .await?;
    }

    Ok(())
}
