use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_table("sso_identities").await? {
        tx.schema()
            .create("sso_identities", |table| {
                table.id();
                table.uuid("uuid");
                table.foreign_id("user_id").constrained().cascade_on_delete();
                table.foreign_id("sso_provider_id").constrained().cascade_on_delete();
                table.string("subject");
                table.string("email").nullable();
                table.timestamp("linked_at");
                table.timestamp("last_used_at").nullable();
                table.timestamps();
            })
            .await?;
    }

    // One hub account per person at the provider, and one person per hub account.
    for columns in [
        vec!["uuid"],
        vec!["sso_provider_id", "subject"],
        vec!["user_id", "sso_provider_id"],
    ] {
        if !tx.schema().has_unique("sso_identities", columns.clone()).await? {
            tx.schema()
                .alter("sso_identities", |table| {
                    table.unique(columns);
                })
                .await?;
        }
    }

    Ok(())
}
