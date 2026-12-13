use laravel::model::{BelongsTo, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::User;

/// An embedded dashboard panel on the startpage, such as a Grafana panel's share URL.
#[model(route_key = "uuid", hooks)]
pub struct Panel {
    #[serde(skip)]
    pub id: u64,
    pub uuid: Uuid,
    pub user_id: u64,
    pub title: String,
    pub url: String,
    #[default]
    pub height: i64,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub user: BelongsTo<User>,
}

crate::models::public_id!(Panel);
