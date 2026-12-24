use laravel::prelude::*;
use serde_json::{Value, json};

use crate::models::GitProvider;

/// The repositories the token can see, for the repository picker. A failure is an answer too.
pub async fn index(git_provider: GitProvider) -> laravel::Result<Json<Value>> {
    Ok(Json(match git_provider.api().repositories().await {
        Ok((repositories, more)) => json!({ "repositories": repositories, "more": more, "error": null }),
        Err(error) => json!({ "repositories": [], "more": false, "error": error.to_string() }),
    }))
}
