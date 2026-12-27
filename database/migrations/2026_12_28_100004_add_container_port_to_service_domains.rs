use laravel::db::Transaction;

/// The container's half of a domain's port pair. Null is unknown.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_column("service_domains", "container_port").await? {
        tx.schema()
            .alter("service_domains", |t| {
                t.integer("container_port").nullable();
            })
            .await?;
    }

    Ok(())
}
