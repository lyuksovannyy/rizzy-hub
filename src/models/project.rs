use laravel::model::{HasMany, model};
use laravel::time::Timestamp;

use crate::models::Service;

/// A group of services, like a Dokploy project. Projects belong to the hub, not to one account.
#[model]
pub struct Project {
    pub id: u64,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[has_many]
    pub services: HasMany<Service>,
}
