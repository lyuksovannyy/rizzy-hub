use laravel::db::Transaction;

/// Who ran a setup, whose hub account the new admin is, and whether a finished setup still has to
/// connect everything. Setups from before this keep both empty: nobody is guessed, and nothing is
/// connected without being asked.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_column("authentik_setups", "user_id").await? {
        tx.schema()
            .alter("authentik_setups", |table| {
                table.foreign_id("user_id").nullable().constrained().null_on_delete();
            })
            .await?;
    }
    if !tx.schema().has_column("authentik_setups", "wiring_due").await? {
        tx.schema()
            .alter("authentik_setups", |table| {
                table.boolean("wiring_due").default(false);
            })
            .await?;
    }

    Ok(())
}
