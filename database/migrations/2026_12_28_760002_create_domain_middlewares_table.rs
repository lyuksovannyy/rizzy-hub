use laravel::db::Transaction;

/// Which middlewares stand in front of which name. A row names one a person made or one that is
/// built in, never both.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_table("domain_middlewares").await? {
        tx.schema()
            .create("domain_middlewares", |table| {
                table.id();
                table.foreign_id("service_domain_id").constrained().cascade_on_delete();
                // Without a cascade: a rule about who gets in never goes from under a name that has it.
                table.foreign_id("middleware_id").nullable().constrained();
                table.string("builtin").length(40).nullable();
                table.timestamps();
                table.unique(["service_domain_id", "middleware_id"]);
                table.unique(["service_domain_id", "builtin"]);
            })
            .await?;
    }

    Ok(())
}
