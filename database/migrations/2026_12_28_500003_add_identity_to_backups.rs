use laravel::db::Transaction;

/// What a backup belongs to, and what a good one left out besides copies. Each column checks for
/// itself: MariaDB commits every DDL statement on its own, so a half-finished run has to be safe
/// to repeat.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_column("backups", "identity").await? {
        tx.schema()
            .alter("backups", |t| {
                t.json("identity").nullable();
            })
            .await?;
    }
    if !tx.schema().has_column("backups", "left").await? {
        tx.schema()
            .alter("backups", |t| {
                t.text("left").nullable();
            })
            .await?;
    }

    Ok(())
}
