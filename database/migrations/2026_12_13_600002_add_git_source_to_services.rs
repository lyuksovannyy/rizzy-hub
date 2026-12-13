use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("services", |table| {
            // A provider with services can't be disconnected, like a server with services...
            table.foreign_id("git_provider_id").nullable().constrained();
            table.string("repository").nullable();
            table.string("branch").nullable();
            table.string("compose_path").nullable();
            table.string("commit").nullable();
            table.text("webhook_secret").nullable();
        })
        .await
}
