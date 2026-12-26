use laravel::db::Transaction;

/// Whether a connection is, or is to be, limited to a group in Authentik. Connections from before
/// groups let everybody in who has an account, and a deploy alone must not shut those people out.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_column("sso_wirings", "limited").await? {
        tx.schema()
            .alter("sso_wirings", |table| {
                table.boolean("limited").default(false);
            })
            .await?;
    }

    Ok(())
}
