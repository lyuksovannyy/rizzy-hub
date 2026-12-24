use laravel::db::Transaction;

/// What a guard is called in Authentik. Left null for the guards that exist already: their name
/// follows from the hostname, and may be shared by two hostnames.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_column("service_domains", "guard_slug").await? {
        tx.schema()
            .alter("service_domains", |table| {
                table.string("guard_slug").nullable();
            })
            .await?;
    }

    Ok(())
}
