use laravel::crypt::Encrypted;
use laravel::model::model;
use laravel::time::Timestamp;

use crate::support::dns::ProviderKind;

/// An account at a DNS host, connected with an API token. Hub-wide, like servers.
#[model]
pub struct DnsProvider {
    pub id: u64,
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
