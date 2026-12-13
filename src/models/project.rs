use laravel::model::{HasMany, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::Service;

/// A group of services, like a Dokploy project. Projects belong to the hub, not to one account.
#[model(route_key = "uuid", hooks)]
pub struct Project {
    #[serde(skip)]
    pub id: u64,
    pub uuid: Uuid,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[has_many]
    pub services: HasMany<Service>,
}

crate::models::public_id!(Project);
