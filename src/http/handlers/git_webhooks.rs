use laravel::config::Section;
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::config::hub::Hub;
use crate::models::Service;
use crate::support::deploys::{self, Action};
use crate::support::git;

/// A push from GitHub or Forgejo. Reachable without a login, so the signature is the only key:
/// an unsigned or wrongly signed request learns nothing beyond a 404.
pub async fn store(
    hub: Section<Hub>,
    service: Service,
    request: Request,
) -> laravel::Result<(StatusCode, Json<Value>)> {
    let not_found = || Ok((StatusCode::NOT_FOUND, Json(json!({ "error": "Not found." }))));

    let Some(secret) = service.webhook_secret.as_deref() else {
        return not_found();
    };
    let signature = ["x-hub-signature-256", "x-forgejo-signature", "x-gitea-signature"]
        .into_iter()
        .find_map(|name| request.header(name));
    let body = request.content().map(|b| b.to_vec()).unwrap_or_default();
    if !signature.is_some_and(|signature| git::signature_matches(secret, &body, signature)) {
        return not_found();
    }

    let event = ["x-github-event", "x-forgejo-event", "x-gitea-event"]
        .into_iter()
        .find_map(|name| request.header(name))
        .unwrap_or_default();
    if event != "push" {
        return Ok((StatusCode::OK, Json(json!({ "ignored": format!("{event} event") }))));
    }

    let payload = payload(&body);
    if git::pushed_branch(&payload) != service.branch.as_deref() {
        return Ok((StatusCode::OK, Json(json!({ "ignored": "another branch" }))));
    }
    if deploys::busy(&service).await? {
        return Ok((
            StatusCode::CONFLICT,
            Json(json!({ "error": "A deploy is already running." })),
        ));
    }

    let deployment = deploys::start(&service, Action::Deploy, Hub::clone(&hub)).await?;

    Ok((StatusCode::ACCEPTED, Json(json!({ "deployment": deployment.id }))))
}

/// The push as JSON, whether sent as `application/json` or GitHub's form-encoded `payload=`.
fn payload(body: &[u8]) -> Value {
    if let Ok(value) = serde_json::from_slice(body) {
        return value;
    }

    url::form_urlencoded::parse(body)
        .find(|(key, _)| key == "payload")
        .and_then(|(_, value)| serde_json::from_str(&value).ok())
        .unwrap_or(Value::Null)
}
