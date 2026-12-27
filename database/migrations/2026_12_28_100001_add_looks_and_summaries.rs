use laravel::db::Transaction;

/// The icon and colour a person gives a project, a service or a server, and a line about the
/// first two. Each column checks for itself: MariaDB commits every DDL statement on its own, so
/// a half-finished run has to be safe to repeat.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    for table in ["projects", "services", "servers"] {
        if !tx.schema().has_column(table, "icon").await? {
            tx.schema()
                .alter(table, |t| {
                    t.text("icon").nullable();
                })
                .await?;
        }
        if !tx.schema().has_column(table, "color").await? {
            tx.schema()
                .alter(table, |t| {
                    t.string("color").nullable();
                })
                .await?;
        }
    }
    for table in ["projects", "services"] {
        if !tx.schema().has_column(table, "summary").await? {
            tx.schema()
                .alter(table, |t| {
                    t.string("summary").length(200).nullable();
                })
                .await?;
        }
    }

    Ok(())
}
