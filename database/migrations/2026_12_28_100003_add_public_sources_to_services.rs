use laravel::db::{self, Transaction, col, values};

/// The address of a repository without an account, and the Compose file as the repository has it:
/// until now that was always the text in force, so existing Git services start with it.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_column("services", "git_url").await? {
        tx.schema()
            .alter("services", |t| {
                t.string("git_url").length(500).nullable();
            })
            .await?;
    }
    if !tx.schema().has_column("services", "repository_compose").await? {
        tx.schema()
            .alter("services", |t| {
                t.long_text("repository_compose").nullable();
            })
            .await?;
    }

    db::table("services")
        .filter(col("repository").is_not_null())
        .filter(col("repository_compose").is_null())
        .update(values! { repository_compose: col("compose") })
        .await?;

    Ok(())
}
