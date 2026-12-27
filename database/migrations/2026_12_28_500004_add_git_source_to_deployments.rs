use laravel::db::Transaction;

/// The repository a deploy took its Compose file from: the service may have another one by now.
/// Safe to repeat.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_column("deployments", "git_source").await? {
        tx.schema()
            .alter("deployments", |t| {
                t.json("git_source").nullable();
            })
            .await?;
    }

    Ok(())
}
