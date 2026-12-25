use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_table("notification_channels").await? {
        tx.schema()
            .create("notification_channels", |table| {
                table.id();
                table.uuid("uuid");
                table.string("name");
                table.string("kind");
                // Encrypted as a whole: the token of most services is part of their address.
                table.text("settings");
                table.string("address");
                table.json("events");
                table.boolean("enabled").default(true);
                table.timestamp("last_sent_at").nullable();
                table.text("last_error").nullable();
                table.timestamps();
            })
            .await?;
    }
    if !tx.schema().has_unique("notification_channels", ["uuid"]).await? {
        tx.schema()
            .alter("notification_channels", |table| {
                table.unique("uuid");
            })
            .await?;
    }

    Ok(())
}
