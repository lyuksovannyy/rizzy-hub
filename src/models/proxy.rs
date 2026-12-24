use laravel::model::{BelongsTo, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::Server;

/// The reverse proxy (Traefik) on one server. It serves every domain attached to it and keeps
/// their certificates renewed on its own.
#[model(route_key = "uuid", hooks)]
pub struct Proxy {
    #[serde(skip)]
    pub id: u64,
    pub uuid: Uuid,
    pub server_id: u64,
    pub acme_email: Option<String>,
    /// Its address on the home network: LAN names and its DNS server answer there.
    pub lan_address: Option<String>,
    /// Whether CoreDNS runs next to Traefik and answers for every local name.
    #[default]
    pub dns: bool,
    /// Space-separated resolvers the DNS server forwards every other name to.
    #[default]
    pub dns_upstream: String,
    #[default]
    pub status: String,
    pub status_detail: Option<String>,
    pub synced_at: Option<Timestamp>,
    /// The push of its routes that is under way. Only `support::proxies` writes this.
    #[serde(skip)]
    pub pusher: Option<String>,
    #[serde(skip)]
    pub pusher_seen_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub server: BelongsTo<Server>,
}

impl Proxy {
    pub fn lan_ip(&self) -> Option<std::net::Ipv4Addr> {
        self.lan_address.as_deref().and_then(|address| address.parse().ok())
    }

    pub fn upstreams(&self) -> Vec<std::net::IpAddr> {
        self.dns_upstream
            .split_whitespace()
            .filter_map(|address| address.parse().ok())
            .collect()
    }
}

crate::models::public_id!(Proxy);
