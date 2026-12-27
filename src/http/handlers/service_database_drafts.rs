use hub_ops::Engine;
use hub_ops::compose_database::add_database;
use hub_ops::labels::Update;
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::models::{Service, parse_env};
use crate::support::registry;

#[laravel::input]
#[validate(authenticated)]
pub struct DraftRequest {
    #[validate(required, max_length(20))]
    pub engine: String,
    /// The Compose service that should get the connection URL.
    #[validate(max_length(128))]
    pub app: Option<String>,
    /// The editor's current text, saved or not.
    #[validate(max_length(200000))]
    pub compose: Option<String>,
    #[validate(max_length(65535))]
    pub env: Option<String>,
}

/// The Compose file and environment with a database added, for the editor to show before the
/// user saves. It is pinned to the newest release. Nothing is stored here.
pub async fn store(service: Service, Valid(form): Valid<DraftRequest>) -> laravel::Result<Json<Value>> {
    if service.source().is_some() {
        return Ok(refused(
            "This Compose file comes from the repository. Add the database there.",
        ));
    }
    let Some(engine) = Engine::from_key(&form.engine) else {
        return Ok(refused("Pick one of the databases on offer."));
    };
    let env_text = form.env.unwrap_or_default();
    let app = form.app.as_deref().filter(|app| !app.is_empty());

    let compose = form.compose.unwrap_or_default();
    let version = registry::versions(engine).await.latest;

    let draft = match add_database(&compose, &parse_env(&env_text), engine, &version, app, Update::Off) {
        Ok(draft) => draft,
        Err(refusal) => return Ok(refused(&refusal)),
    };
    let mut env = env_text.trim_end().to_owned();
    for (key, value) in &draft.env {
        if !env.is_empty() {
            env.push('\n');
        }
        env.push_str(&format!("{key}={value}"));
    }
    env.push('\n');

    Ok(Json(json!({
        "compose": draft.compose,
        "env": env,
        "service": draft.service,
        "url_variable": draft.url_variable,
        "engine": engine.label(),
        "error": null,
    })))
}

/// A refusal is an answer too: the editor shows it where the user clicked.
fn refused(message: &str) -> Json<Value> {
    Json(json!({ "error": message }))
}
