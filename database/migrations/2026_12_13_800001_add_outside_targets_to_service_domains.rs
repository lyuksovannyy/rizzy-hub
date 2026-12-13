use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("service_domains", |table| {
            // Null for routes to something the hub doesn't run, such as a mail server's web UI.
            table.foreign_id("service_id").nullable().change();
            // Where those routes go, as the proxy's server reaches it, such as 127.0.0.1.
            table.string("target_host").nullable();
            table.boolean("target_https").default(false);
        })
        .await
}
