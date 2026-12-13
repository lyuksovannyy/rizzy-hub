use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("services", |table| {
            table.integer("backup_hour").default(3);
        })
        .await?;

    tx.schema()
        .alter("databases", |table| {
            table.string("backup_schedule").default("daily");
            table.integer("backup_keep").default(7);
            table.integer("backup_hour").default(3);
        })
        .await
}
