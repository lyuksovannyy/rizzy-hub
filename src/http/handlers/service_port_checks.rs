use laravel::prelude::*;
use serde_json::{Value, json};

use crate::models::{Service, ServiceDomain};

#[laravel::query]
pub struct Asked {
    /// As typed: `8080` or `8080:80`.
    pub port: String,
    /// `http`, `tcp` or `udp`.
    pub protocol: String,
    /// Raw names only, as typed. Empty means the same as `port`.
    pub public_port: Option<String>,
    /// The typed name of a new domain: its ending decides which proxy opens the public port, and where.
    pub hostname: Option<String>,
    /// The domain that is edited, by its UUID.
    pub domain: Option<String>,
}

/// What is against leading a name of the service to a port. Asked for while it is typed.
pub async fn index(service: Service, Query(asked): Query<Asked>) -> laravel::Result<Json<Value>> {
    if let Some(uuid) = asked.domain.as_deref().filter(|uuid| !uuid.is_empty()) {
        let edited = ServiceDomain::by_uuid(uuid).await?;
        if edited.is_none_or(|domain| domain.service_id != Some(service.id)) {
            laravel::abort!(404);
        }
    }

    Ok(Json(json!({ "finding": null, "public_finding": null })))
}
