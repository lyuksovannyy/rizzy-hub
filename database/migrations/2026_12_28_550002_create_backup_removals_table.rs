use laravel::db::Transaction;

/// Backups that go once the service they are of is gone. Nothing here refers to that service's rows:
/// they are deleted first.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_table("backup_removals").await? {
        tx.schema()
            .create("backup_removals", |table| {
                table.id();
                table.big_integer("service_id").unsigned();
                table.big_integer("deployment_id").unsigned().nullable();
                table.string("service_name");
                table.string("folder");
                table.json("objects");
                table.string("runner").nullable();
                table.timestamp("heartbeat_at").nullable();
                table.timestamps();
            })
            .await?;
    }

    Ok(())
}
