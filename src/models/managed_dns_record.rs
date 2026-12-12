use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::DnsProvider;

/// A record the hub created on its own behalf, such as one a project's service needs.
/// The panel refuses to edit or delete these by hand so the owner's view stays true.
#[model]
pub struct ManagedDnsRecord {
    pub id: u64,
    pub dns_provider_id: u64,
    pub zone_id: String,
    pub record_id: String,
    pub name: String,
    pub record_type: String,
    pub owner: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub dns_provider: BelongsTo<DnsProvider>,
}
