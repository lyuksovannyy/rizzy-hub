use laravel::model::{BelongsTo, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::User;

#[model(route_key = "uuid", hooks)]
pub struct Bookmark {
    #[serde(skip)]
    pub id: u64,
    pub uuid: Uuid,
    pub user_id: u64,
    pub title: String,
    pub url: String,
    pub icon: Option<String>,
    #[default]
    pub category: String,
    #[default]
    pub position: i64,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub user: BelongsTo<User>,
}

crate::models::public_id!(Bookmark);
