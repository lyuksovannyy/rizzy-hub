use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::{Proxy, Service};

/// A hostname a service is reachable on, served by one proxy: HTTPS for `http`, a raw port
/// for `tcp` and `udp`.
#[model]
pub struct ServiceDomain {
    pub id: u64,
    pub service_id: u64,
    pub proxy_id: u64,
    pub hostname: String,
    pub protocol: String,
    /// `public`, `lan` or `internal` (WireGuard only).
    #[default]
    pub scope: String,
    pub port: i64,
    pub public_port: i64,
    pub srv_service: Option<String>,
    #[default]
    pub proxied: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub service: BelongsTo<Service>,
    #[belongs_to]
    pub proxy: BelongsTo<Proxy>,
}

impl ServiceDomain {
    /// Who owns this domain's DNS records in `managed_dns_records`.
    pub fn dns_owner(&self) -> String {
        format!("domain:{}", self.id)
    }

    pub fn scope_kind(&self) -> hub_ops::proxy::Scope {
        hub_ops::proxy::Scope::parse(&self.scope).unwrap_or(hub_ops::proxy::Scope::Public)
    }
}
