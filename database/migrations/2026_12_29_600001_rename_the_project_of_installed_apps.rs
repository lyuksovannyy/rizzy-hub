use laravel::db::{self, Transaction, col, values};

const BEFORE: &str = "Apps";
const NOW: &str = "Installed apps";

/// The project that apps from the catalog are installed into was called like the tab. The hub
/// knows it by its name alone, so it is renamed here and not at the next install: until then it
/// would go on under the old one.
///
/// Only a project that holds such an install is that one. T3 Code has a project of its own, and an
/// "Apps" with nothing but somebody's own services is theirs.
pub async fn migrate(_: &mut Transaction<'_>) -> laravel::Result<()> {
    let installed: Vec<u64> = db::table("services")
        .filter(
            col("id").is_in(
                db::table("app_installs")
                    .select(["service_id"])
                    .filter(col("app_key").ne("t3code")),
            ),
        )
        .pluck("project_id")
        .await?;
    // MariaDB finds "apps" too, which the hub never wrote.
    let named: Vec<(u64, String)> = db::table("projects")
        .select(["id", "name"])
        .filter(col("name").eq(BEFORE))
        .order_by(col("id").asc())
        .get()
        .await?;
    let Some((id, _)) = named
        .into_iter()
        .find(|(id, name)| name == BEFORE && installed.contains(id))
    else {
        return Ok(());
    };
    if db::table("projects").filter(col("name").eq(NOW)).exists().await? {
        tracing::warn!(
            "There is a project called \"{NOW}\" already, so \"{BEFORE}\" keeps its name and its services. \
             New installs go into \"{NOW}\"."
        );
        return Ok(());
    }

    db::table("projects")
        .filter(col("id").eq(id))
        .update(values! { name: NOW })
        .await?;

    Ok(())
}
