use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("certificates", |table| {
            table.id();
            // "authority", "local:<proxy id>", "*.example.com" or "acme-account".
            table.string("name").unique();
            table.string("kind");
            // Comma-separated names the certificate covers.
            table.text("domains");
            table.long_text("cert_pem");
            table.long_text("key_pem");
            table.timestamp("expires_at").nullable();
            table.text("error").nullable();
            table.timestamps();
        })
        .await
}
