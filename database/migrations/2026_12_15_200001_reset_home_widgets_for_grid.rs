use laravel::db::Transaction;

/// Saved layouts used widths ("small"/"large"), which the grid can't place; everyone starts from the default grid.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("UPDATE users SET home_widgets = '[]'").statement().await?;
    Ok(())
}
