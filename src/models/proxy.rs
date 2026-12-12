use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::Server;

/// The reverse proxy (Traefik) on one server. It serves every domain attached to it and keeps
/// their certificates renewed on its own.
#[model]
pub struct Proxy {
    pub id: u64,
    pub server_id: u64,
    pub acme_email: Option<String>,
    #[default]
    pub status: String,
    pub status_detail: Option<String>,
    pub synced_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub server: BelongsTo<Server>,
}
