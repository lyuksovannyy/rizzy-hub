use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("appearances", |table| {
            table.id();
            table.string("panel_name").nullable();
            table.string("theme").default("dark");
            table.string("accent").default("emerald");
            table.string("radius").default("medium");
            table.string("font").default("system");
            table.string("icon_style").default("normal");
            // File names inside HUB_DATA_DIR/appearance; null means none.
            table.string("background").nullable();
            table.integer("background_dim").default(70);
            table.string("favicon").nullable();
            table.timestamps();
        })
        .await
}
