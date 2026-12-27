use laravel::db::Transaction;

/// What a deploy left running, what somebody else needs to finish or undo it, and what an
/// automatic update changed. Null on every row from before: its containers are all made afresh
/// by the next deploy.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    for column in ["containers", "held"] {
        if !tx.schema().has_column("deployments", column).await? {
            tx.schema()
                .alter("deployments", |t| {
                    t.long_text(column).nullable();
                })
                .await?;
        }
    }
    if !tx.schema().has_column("deployments", "updated_images").await? {
        tx.schema()
            .alter("deployments", |t| {
                t.json("updated_images").nullable();
            })
            .await?;
    }

    Ok(())
}
