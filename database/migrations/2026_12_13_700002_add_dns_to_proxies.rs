use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("proxies", |table| {
            // The proxy's address on the home network, where LAN names and its DNS server live.
            table.string("lan_address").nullable();
            table.boolean("dns").default(false);
            table.string("dns_upstream").default("1.1.1.1 1.0.0.1");
        })
        .await
}
