use laravel::crypt;
use laravel::prelude::*;
use serde::Serialize;
use serde_json::{Value, json};

use crate::models::Service;

const UNREADABLE: &str = "This draft can't be opened any more.";

/// Exactly one of the two.
#[laravel::input]
#[validate(authenticated)]
pub struct DraftRequest {
    /// To seal.
    pub content: Option<TextDraft>,
    /// To open.
    #[validate(max_length(900000))]
    pub sealed: Option<String>,
}

/// An unsaved Compose file or environment of a service page, with what it was edited from.
#[laravel::input]
#[derive(Serialize)]
pub struct TextDraft {
    #[validate(required, max_length(36))]
    pub service: String,
    /// The Compose file's path in the repository; none for one written by hand.
    #[validate(max_length(300))]
    pub path: Option<String>,
    #[validate(max_length(200000))]
    pub compose: Option<String>,
    #[validate(max_length(64))]
    pub compose_opened: Option<String>,
    #[validate(max_length(65535))]
    pub env: Option<String>,
    #[validate(max_length(500000))]
    pub env_opened: Option<String>,
}

/// Seals a draft for the browser to keep, or opens one it kept. Both texts can hold passwords, and
/// what a browser stores can be read without unlocking the hub. Nothing is stored here.
pub async fn store(service: Service, Valid(form): Valid<DraftRequest>) -> laravel::Result<Json<Value>> {
    let own = |draft: &TextDraft| draft.service == service.uuid.to_string();

    match (form.content, form.sealed) {
        (Some(draft), None) if own(&draft) => {
            let sealed = crypt::encrypt_string(&serde_json::to_string(&draft)?)?;
            Ok(Json(json!({ "sealed": sealed })))
        }
        (None, Some(sealed)) => {
            let draft = crypt::decrypt_string(&sealed)
                .ok()
                .and_then(|text| serde_json::from_str::<TextDraft>(&text).ok())
                .filter(own);
            Ok(Json(match draft {
                Some(draft) => json!({ "content": draft }),
                None => json!({ "error": UNREADABLE }),
            }))
        }
        _ => Err(laravel::abort(422)),
    }
}
