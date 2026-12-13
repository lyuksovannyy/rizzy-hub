use laravel::crypt::Encrypted;
use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::support::dns::ProviderKind;

/// An account at a DNS host, connected with an API token. Hub-wide, like servers.
#[model(route_key = "uuid", hooks)]
pub struct DnsProvider {
    #[serde(skip)]
    pub id: u64,
    pub uuid: Uuid,
    pub name: String,
    pub kind: String,
    #[serde(skip)]
    pub token: Encrypted<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl DnsProvider {
    pub fn provider_kind(&self) -> ProviderKind {
        ProviderKind::parse(&self.kind).unwrap_or(ProviderKind::Cloudflare)
    }
}

crate::models::public_id!(DnsProvider);
