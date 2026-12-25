use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_table("health_problems").await? {
        tx.schema()
            .create("health_problems", |table| {
                table.id();
                table.string("kind");
                // What it is about, among the problems of its kind: a server, a container's name.
                table.string("subject");
                table.foreign_id("server_id").nullable().constrained().cascade_on_delete();
                table.big_integer("bad_samples").default(1);
                table.timestamp("alerted_at").nullable();
                table.timestamps();
            })
            .await?;
    }

    Ok(())
}
