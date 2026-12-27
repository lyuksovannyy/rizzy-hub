use hub_ops::Engine;
use laravel::prelude::*;

use crate::support::registry::{self, Versions};

/// The versions to choose from when a database is added to a Compose file.
pub async fn show(Params(engine): Params<String>) -> laravel::Result<Json<Versions>> {
    let engine = Engine::from_key(&engine).or_abort(404)?;

    Ok(Json(registry::versions(engine).await))
}
