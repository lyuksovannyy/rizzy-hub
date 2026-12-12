use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("service_domains", |table| {
            table.id();
            table.foreign_id("service_id").constrained().cascade_on_delete();
            table.foreign_id("proxy_id").constrained();
            table.string("hostname");
            // http, tcp or udp.
            table.string("protocol");
            // The port the service publishes on its own server.
            table.integer("port");
            // Where the proxy listens: 443 for http, the raw port otherwise.
            table.integer("public_port");
            table.string("srv_service").nullable();
            table.boolean("proxied").default(false);
            table.timestamps();
        })
        .await
}
