use laravel::db::{self, Transaction, col, values};

/// Keeps "asks for a sign-in" apart from the Authentik that answers it: the foreign key goes
/// null with the Authentik, and the domain must not open up when it does.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_column("service_domains", "guarded").await? {
        tx.schema()
            .alter("service_domains", |table| {
                table.boolean("guarded").default(false);
            })
            .await?;
    }

    db::table("service_domains")
        .filter(!col("authentik_id").is_null())
        .update(values! { guarded: true })
        .await?;

    Ok(())
}
