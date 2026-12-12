use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::User;

#[model]
pub struct Passkey {
    pub id: u64,
    pub user_id: u64,
    pub name: String,
    #[serde(skip)]
    pub credential: String,
    pub last_used_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub user: BelongsTo<User>,
}

impl Passkey {
    pub fn webauthn_passkey(&self) -> Option<webauthn_rs::prelude::Passkey> {
        serde_json::from_str(&self.credential).ok()
    }
}
