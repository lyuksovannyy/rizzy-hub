use laravel::config::Section;
use laravel::http::File;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::Database;

/// Downloads a fresh, consistent dump: the same file a backup uploads.
pub async fn show(hub: Section<Hub>, database: Database) -> laravel::Result<Response> {
    let dir = std::path::absolute(hub.data_dir().join("dumps"))?;
    tokio::fs::create_dir_all(&dir).await?;
    let name = format!(
        "{}-{}.{}",
        database.name,
        laravel::now().format("%Y%m%d-%H%M%S"),
        database.kind().dump_extension()
    );
    let path = dir.join(format!("{}-{name}", laravel::str::random(8)));

    match database.dump(&hub, &path).await {
        Ok(_) => Ok(File::download(path).name(name).delete_after_send().into_response()),
        Err(error) => {
            inertia::flash("error", format!("Dump failed: {error}"))?;
            Ok(Redirect::back().into_response())
        }
    }
}
