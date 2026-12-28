use laravel::db::Transaction;

/// Rules a person made for the names the proxies serve, each usable on many of them.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_table("middlewares").await? {
        tx.schema()
            .create("middlewares", |table| {
                table.id();
                table.uuid("uuid").unique();
                table.string("name").length(60).unique();
                table.string("kind");
                table.long_text("options");
                table.timestamps();
            })
            .await?;
    }

    Ok(())
}
