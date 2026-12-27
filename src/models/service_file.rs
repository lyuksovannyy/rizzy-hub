use laravel::crypt::Encrypted;
use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::support::git;

/// A file a service uses in place of the one in its repository. `support::git` writes these.
#[model(route_key = "uuid", hooks)]
pub struct ServiceFile {
    #[serde(skip)]
    pub id: u64,
    pub uuid: Uuid,
    #[serde(skip)]
    pub service_id: u64,
    pub path: String,
    #[serde(skip)]
    pub content: Encrypted<String>,
    /// SHA-256 of the repository's file it was made from; `None` when the repository had none.
    #[serde(skip)]
    pub base_hash: Option<String>,
    /// SHA-256 of the repository's file when the hub last looked; `None` when it had none.
    #[serde(skip)]
    pub repository_hash: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl ServiceFile {
    /// Whether the repository's file, given as it is now, is another than the one it was made from.
    pub fn is_outdated(&self, original: Option<&[u8]>) -> bool {
        original.map(git::version) != self.base_hash
    }

    /// The same, by what the hub last saw of the repository.
    pub fn was_outdated(&self) -> bool {
        self.repository_hash != self.base_hash
    }
}

crate::models::public_id!(ServiceFile);
