use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("backups", |table| {
            table.id();
            table.foreign_id("service_id").constrained().cascade_on_delete();
            table.string("trigger").default("manual");
            table.string("status").default("queued");
            table.string("prefix");
            table.text("volumes").nullable();
            table.text("dumps").nullable();
            table.big_integer("size_bytes").default(0);
            table.long_text("log").nullable();
            table.timestamp("finished_at").nullable();
            table.timestamps();
        })
        .await?;

    tx.schema()
        .create("backup_copies", |table| {
            table.id();
            table.foreign_id("backup_id").constrained().cascade_on_delete();
            table.foreign_id("s3_destination_id").constrained().cascade_on_delete();
            table.string("status").default("queued");
            table.text("detail").nullable();
            table.timestamp("finished_at").nullable();
            table.timestamps();
        })
        .await
}
