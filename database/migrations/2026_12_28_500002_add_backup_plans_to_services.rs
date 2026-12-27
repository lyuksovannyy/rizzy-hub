use laravel::db::{self, Condition, Transaction, col, values};

/// The number a service kept unless somebody chose another.
const OLD_KEEP: i64 = 7;

/// Backups become something a service opts into. One that is backed up today stays so, with its
/// own settings; every other one goes off. Whoever has a good backup, or chose how many to keep,
/// keeps that number: following the project would cut seven to three, and the next backup, made by
/// hand or at night, would delete the rest.
///
/// `backup_enabled` is null until a row has been decided, so a run that was cut off goes on where
/// it stopped and a second one leaves later choices alone.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_column("services", "backup_inherits").await? {
        tx.schema()
            .alter("services", |t| {
                t.boolean("backup_inherits").default(true);
            })
            .await?;
    }
    if !tx.schema().has_column("services", "backup_enabled_at").await? {
        tx.schema()
            .alter("services", |t| {
                t.timestamp("backup_enabled_at").nullable();
            })
            .await?;
    }
    if !tx.schema().has_column("services", "backup_enabled").await? {
        tx.schema()
            .alter("services", |t| {
                t.boolean("backup_enabled").nullable();
            })
            .await?;
    }

    decide().await?;

    tx.schema()
        .alter("services", |t| {
            t.boolean("backup_enabled").default(false).change();
            t.integer("backup_keep").default(3).change();
        })
        .await
}

async fn decide() -> laravel::Result<()> {
    let undecided = |rows: Condition| {
        db::table("services")
            .filter(col("backup_enabled").is_null())
            .filter(rows)
    };
    let has_good_backup = || {
        db::exists(
            db::table("backups")
                .filter(col("backups.service_id").eq(col("services.id")))
                .filter(col("backups.status").eq("succeeded")),
        )
    };
    let is_off = || col("backup_schedule").eq("off");
    let chose_a_number = || col("backup_keep").ne(OLD_KEEP);

    undecided(has_good_backup() & !is_off())
        .update(values! {
            backup_enabled: true,
            backup_inherits: false,
            backup_enabled_at: laravel::now(),
        })
        .await?;
    // `off` is no schedule any more, so it becomes the usual one: this one and the last.
    undecided(is_off() & (has_good_backup() | chose_a_number()))
        .update(values! {
            backup_enabled: false,
            backup_inherits: false,
            backup_schedule: "daily",
        })
        .await?;
    undecided(!is_off() & chose_a_number())
        .update(values! { backup_enabled: false, backup_inherits: false })
        .await?;
    undecided(is_off())
        .update(values! { backup_enabled: false, backup_inherits: true, backup_schedule: "daily" })
        .await?;
    undecided(!is_off())
        .update(values! { backup_enabled: false, backup_inherits: true })
        .await?;

    Ok(())
}
