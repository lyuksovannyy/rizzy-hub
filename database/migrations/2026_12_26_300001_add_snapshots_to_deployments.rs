use laravel::db::Transaction;

/// What a rollback needs to know about a deploy, and what stopping one does. Each column checks
/// for itself: MariaDB commits every DDL statement on its own, so a half-finished run has to be
/// safe to repeat.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    macro_rules! add {
        ($table:literal, $name:literal, $column:expr) => {
            if !tx.schema().has_column($table, $name).await? {
                tx.schema().alter($table, $column).await?;
            }
        };
    }

    add!("deployments", "compose", |t| {
        t.long_text("compose").nullable();
    });
    add!("deployments", "env", |t| {
        t.long_text("env").nullable();
    });
    add!("deployments", "commit", |t| {
        t.string("commit").nullable();
    });
    // Null is the hub's own machine. No foreign key: a server that is gone must not look like it.
    add!("deployments", "server_id", |t| {
        t.foreign_id("server_id").nullable();
    });
    add!("deployments", "images", |t| {
        t.json("images").nullable();
    });
    add!("deployments", "images_gone", |t| {
        t.boolean("images_gone").default(false);
    });
    add!("deployments", "changed", |t| {
        t.boolean("changed").nullable();
    });
    add!("deployments", "restores_id", |t| {
        t.foreign_id("restores_id").nullable();
    });
    add!("deployments", "cancel_requested_at", |t| {
        t.timestamp("cancel_requested_at").nullable();
    });
    add!("services", "auto_rollback", |t| {
        t.boolean("auto_rollback").default(false);
    });

    Ok(())
}
