use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // The container engine the hub drives on the server: `podman` or `docker`.
    tx.schema()
        .alter("servers", |table| {
            table.string("runtime").default("podman");
        })
        .await?;

    Ok(())
}
