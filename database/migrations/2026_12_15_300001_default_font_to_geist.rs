use laravel::db::Transaction;

/// The Dokploy panel look sets in Geist; a hub still on the old default font moves with it.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("appearances", |table| {
            table.string("font").default("geist").change();
        })
        .await?;
    tx.query("UPDATE appearances SET font = 'geist' WHERE font = 'system'")
        .statement()
        .await?;
    Ok(())
}
