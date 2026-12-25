use laravel::db::Transaction;

/// What the hub connected, or tried to connect, to its Authentik: one row for the hub itself, each
/// app and each guarded domain. What was connected before this table has no row until it is wired
/// again.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_table("sso_wirings").await? {
        tx.schema()
            .create("sso_wirings", |table| {
                table.id();
                table.uuid("uuid").unique();
                table.string("target").unique();
                table
                    .foreign_id("authentik_id")
                    .references("services")
                    .cascade_on_delete();
                table.foreign_id("service_id").nullable().constrained().cascade_on_delete();
                table
                    .foreign_id("service_domain_id")
                    .nullable()
                    .constrained()
                    .cascade_on_delete();
                table
                    .foreign_id("sso_provider_id")
                    .nullable()
                    .constrained()
                    .null_on_delete();
                table.string("state");
                table.string("group_name").nullable();
                table.string("group_uuid").nullable();
                table.text("address").nullable();
                table.text("problem").nullable();
                table.timestamp("wired_at").nullable();
                table.string("runner").nullable();
                table.timestamp("heartbeat_at").nullable();
                table.timestamps();
            })
            .await?;
    }

    Ok(())
}
