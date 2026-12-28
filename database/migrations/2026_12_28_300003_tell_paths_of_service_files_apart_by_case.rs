use laravel::db::{Driver, Transaction};

/// A repository may have `Dockerfile` beside `dockerfile`. MariaDB takes them for one unless the
/// column says otherwise; SQLite tells them apart anyway.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if matches!(tx.driver(), Driver::MariaDb | Driver::MySql) {
        tx.query(
            "ALTER TABLE service_files MODIFY path VARCHAR(300) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin NOT NULL",
        )
        .statement()
        .await?;
    }

    Ok(())
}
