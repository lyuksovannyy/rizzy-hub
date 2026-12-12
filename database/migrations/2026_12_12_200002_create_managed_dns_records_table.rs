use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("managed_dns_records", |table| {
            table.id();
            table.foreign_id("dns_provider_id").constrained().cascade_on_delete();
            table.string("zone_id");
            table.string("record_id").unique();
            table.string("name");
            table.string("record_type");
            table.string("owner").index();
            table.timestamps();
        })
        .await
}
