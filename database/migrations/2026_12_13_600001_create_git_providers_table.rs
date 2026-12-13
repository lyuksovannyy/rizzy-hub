use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("git_providers", |table| {
            table.id();
            table.string("name");
            table.string("kind");
            table.string("base_url");
            table.string("account");
            table.text("token");
            table.timestamps();
        })
        .await
}
