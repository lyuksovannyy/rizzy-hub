use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_table("server_samples").await? {
        tx.schema()
            .create("server_samples", |table| {
                table.id();
                // None is the hub's own machine, as everywhere.
                table.foreign_id("server_id").nullable().constrained().cascade_on_delete();
                table.boolean("reachable");
                table.big_integer("cpu_percent").nullable();
                table.big_integer("memory_used_bytes").nullable();
                table.big_integer("memory_total_bytes").nullable();
                table.big_integer("disk_used_bytes").nullable();
                table.big_integer("disk_total_bytes").nullable();
                table.json("containers").nullable();
                table.timestamp("created_at");
            })
            .await?;
    }

    Ok(())
}
