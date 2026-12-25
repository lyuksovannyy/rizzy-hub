use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_column("health_problems", "good_samples").await? {
        tx.schema()
            .alter("health_problems", |table| {
                table.big_integer("good_samples").default(0);
            })
            .await?;
    }
    if !tx.schema().has_column("health_problems", "ended_at").await? {
        tx.schema()
            .alter("health_problems", |table| {
                table.timestamp("ended_at").nullable();
            })
            .await?;
    }
    if !tx.schema().has_column("health_problems", "relapsed").await? {
        tx.schema()
            .alter("health_problems", |table| {
                table.boolean("relapsed").default(false);
            })
            .await?;
    }

    Ok(())
}
