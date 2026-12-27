use laravel::db::Transaction;

/// What a project's services are backed up with unless they say otherwise. The defaults are those
/// of `config::backups::DEFAULTS` on the day this was written. Each column checks for itself:
/// MariaDB commits every DDL statement on its own, so a half-finished run has to be safe to repeat.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_column("projects", "backup_enabled").await? {
        tx.schema()
            .alter("projects", |t| {
                t.boolean("backup_enabled").default(false);
            })
            .await?;
    }
    if !tx.schema().has_column("projects", "backup_schedule").await? {
        tx.schema()
            .alter("projects", |t| {
                t.string("backup_schedule").default("daily");
            })
            .await?;
    }
    if !tx.schema().has_column("projects", "backup_hour").await? {
        tx.schema()
            .alter("projects", |t| {
                t.integer("backup_hour").default(3);
            })
            .await?;
    }
    if !tx.schema().has_column("projects", "backup_keep").await? {
        tx.schema()
            .alter("projects", |t| {
                t.integer("backup_keep").default(3);
            })
            .await?;
    }

    Ok(())
}
