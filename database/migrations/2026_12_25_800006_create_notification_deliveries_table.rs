use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_table("notification_deliveries").await? {
        tx.schema()
            .create("notification_deliveries", |table| {
                table.id();
                table.foreign_id("notification_id").constrained().cascade_on_delete();
                table.foreign_id("notification_channel_id").constrained().cascade_on_delete();
                table.big_integer("attempts").default(0);
                table.timestamp("sent_at").nullable();
                table.text("error").nullable();
                table.timestamps();
            })
            .await?;
    }

    Ok(())
}
