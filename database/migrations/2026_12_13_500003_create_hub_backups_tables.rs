use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("recovery_keys", |table| {
            table.id();
            // The public half only: the secret half is shown to the owner once and never stored.
            table.string("recipient");
            table.timestamps();
        })
        .await?;

    tx.schema()
        .create("hub_backups", |table| {
            table.id();
            table.foreign_id("recovery_key_id").constrained();
            table.string("trigger").default("manual");
            table.string("status").default("queued");
            table.string("key");
            table.big_integer("size_bytes").default(0);
            table.text("stored_on").nullable();
            table.long_text("log").nullable();
            table.timestamp("finished_at").nullable();
            table.timestamps();
        })
        .await
}
