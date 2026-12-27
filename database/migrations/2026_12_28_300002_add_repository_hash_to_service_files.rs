use laravel::db::Transaction;

/// What the repository held at the path when the hub last looked, so a page can tell that it is
/// another file by now without asking the repository. Until then it is the one a file was made from.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_column("service_files", "repository_hash").await? {
        tx.schema()
            .alter("service_files", |table| {
                table.string("repository_hash").length(64).nullable();
            })
            .await?;
    }
    tx.query("UPDATE service_files SET repository_hash = base_hash WHERE repository_hash IS NULL")
        .statement()
        .await?;

    Ok(())
}
