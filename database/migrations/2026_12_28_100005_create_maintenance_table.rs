use laravel::db::{self, Transaction, values};

/// When and what the hub cleans up, and when it looks for newer images. One row, made
/// here with the columns' defaults.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_table("maintenance").await? {
        tx.schema()
            .create("maintenance", |table| {
                table.id();
                table.boolean("cleanup_enabled").default(true);
                table.integer("cleanup_hour").default(5);
                table.integer("kept_versions").default(2);
                table.boolean("cleanup_leftovers").default(true);
                table.boolean("cleanup_untagged").default(false);
                table.integer("cleanup_untagged_days").default(7);
                table.timestamp("cleaned_at").nullable();
                table.json("cleanup_report").nullable();
                table.integer("updates_hour").default(4);
                table.timestamp("updates_checked_at").nullable();
                table.timestamps();
            })
            .await?;
    }

    if !db::table("maintenance").exists().await? {
        let now = laravel::now().timestamp();
        db::table("maintenance")
            .insert(values! { created_at: now, updated_at: now })
            .await?;
    }

    Ok(())
}
