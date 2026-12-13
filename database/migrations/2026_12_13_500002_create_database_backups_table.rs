use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("database_backups", |table| {
            table.id();
            table.foreign_id("database_id").constrained().cascade_on_delete();
            table.string("trigger").default("manual");
            table.string("status").default("queued");
            table.string("key");
            table.big_integer("size_bytes").default(0);
            // Names of the destinations holding it, one per line.
            table.text("stored_on").nullable();
            table.long_text("log").nullable();
            table.timestamp("finished_at").nullable();
            table.timestamps();
        })
        .await
}
