use laravel::prelude::*;
use serde_json::{Value, json};

use crate::models::GitProvider;

/// The repositories the token can see, for the repository picker. A failure is an answer too.
pub async fn index(git_provider: GitProvider) -> laravel::Result<Json<Value>> {
    Ok(Json(match git_provider.api().repositories().await {
        Ok(repositories) => json!({ "repositories": repositories, "error": null }),
        Err(error) => json!({ "repositories": [], "error": error.to_string() }),
    }))
}
