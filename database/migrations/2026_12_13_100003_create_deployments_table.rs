use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("deployments", |table| {
            table.id();
            table.foreign_id("service_id").constrained().cascade_on_delete();
            table.string("action").default("deploy");
            table.string("status").default("queued");
            table.long_text("log").nullable();
            table.timestamp("finished_at").nullable();
            table.timestamps();
        })
        .await
}
