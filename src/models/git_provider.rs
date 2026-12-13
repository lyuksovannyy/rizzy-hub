use laravel::crypt::Encrypted;
use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::support::git::{Api, ProviderKind};

/// A GitHub or Forgejo account, connected with an access token. Hub-wide, like servers.
#[model(route_key = "uuid", hooks)]
pub struct GitProvider {
    #[serde(skip)]
    pub id: u64,
    pub uuid: Uuid,
    pub name: String,
    pub kind: String,
    /// Where the provider's web UI lives, such as `https://github.com` or `https://git.home.lan`.
    pub base_url: String,
    /// The user the token belongs to, as the provider reported it when connecting.
    pub account: String,
    #[serde(skip)]
    pub token: Encrypted<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl GitProvider {
    pub fn provider_kind(&self) -> ProviderKind {
        ProviderKind::parse(&self.kind).unwrap_or(ProviderKind::Forgejo)
    }

    pub fn api(&self) -> Api<'_> {
        Api::new(self.provider_kind(), &self.base_url, &self.token)
    }
}

crate::models::public_id!(GitProvider);
