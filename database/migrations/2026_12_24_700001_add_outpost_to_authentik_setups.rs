use laravel::db::Transaction;

/// Where an Authentik's web server was last seen answering, which is the only place the proxies
/// ask about guarded domains. Left null for the installs that exist: the next push of a proxy
/// looks for itself.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_column("authentik_setups", "outpost").await? {
        tx.schema()
            .alter("authentik_setups", |table| {
                table.string("outpost").nullable();
            })
            .await?;
    }
    if !tx.schema().has_column("authentik_setups", "outpost_revision").await? {
        tx.schema()
            .alter("authentik_setups", |table| {
                // Counts the changes, so a look from before one can't write over it.
                table.big_integer("outpost_revision").default(0);
            })
            .await?;
    }

    Ok(())
}
