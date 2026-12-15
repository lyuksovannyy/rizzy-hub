use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // An icon the user picked for a bookmark, as a small data: URL; without one the browser loads the site's favicon.
    tx.schema()
        .alter("bookmarks", |table| {
            table.text("icon").nullable();
        })
        .await
}
