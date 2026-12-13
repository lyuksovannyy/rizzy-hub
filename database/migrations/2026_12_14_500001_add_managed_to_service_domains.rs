use laravel::db::{self, Transaction, col, values};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // The `.internal` name the hub gives a service after its first deploy. Apps such as T3
    // Code link to each other through it, so it lives as long as the service does.
    tx.schema()
        .alter("service_domains", |table| {
            table.boolean("managed").default(false);
        })
        .await?;

    db::table("service_domains")
        .filter(col("scope").eq("internal"))
        .filter(col("protocol").eq("http"))
        .filter(col("service_id").is_not_null())
        .update(values! { managed: true })
        .await?;

    Ok(())
}
