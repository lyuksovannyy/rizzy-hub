use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_table("sso_providers").await? {
        tx.schema()
            .create("sso_providers", |table| {
                table.id();
                table.uuid("uuid");
                table.string("name");
                // Exactly as the provider spells it, a trailing slash included: ID tokens are compared with it.
                table.string("issuer");
                table.string("client_id");
                table.text("client_secret");
                table.string("scopes");
                table.string("button_label").nullable();
                table.boolean("enabled").default(true);
                table.json("discovery").nullable();
                table.timestamp("discovered_at").nullable();
                table.timestamps();
            })
            .await?;
    }

    // Added apart from the table: MariaDB commits each statement, so a run may stop in between...
    if !tx.schema().has_unique("sso_providers", ["uuid"]).await? {
        tx.schema()
            .alter("sso_providers", |table| {
                table.unique("uuid");
            })
            .await?;
    }

    Ok(())
}
