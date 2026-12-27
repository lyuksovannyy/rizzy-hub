use hub_ops::proxy::Protocol;
use laravel::model::{BelongsTo, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::{Proxy, Service};
use crate::support::port_pairs::{Published, container_behind};

/// A hostname a service is reachable on, served by one proxy: HTTPS for `http`, a raw port
/// for `tcp` and `udp`. Without a service it routes to `target_host` instead: something
/// already running outside the hub, such as Mailcow's web interface on 127.0.0.1.
#[model(route_key = "uuid", hooks)]
pub struct ServiceDomain {
    #[serde(skip)]
    pub id: u64,
    pub uuid: Uuid,
    pub service_id: Option<u64>,
    pub proxy_id: u64,
    pub hostname: String,
    pub protocol: String,
    /// `public`, `lan` or `internal` (inside WireGuard).
    #[default]
    pub scope: String,
    pub port: i64,
    /// The port in the container behind `port`, when it is known.
    pub container_port: Option<i64>,
    pub public_port: i64,
    pub srv_service: Option<String>,
    #[default]
    pub proxied: bool,
    pub target_host: Option<String>,
    /// The outside target speaks HTTPS, usually self-signed.
    #[default]
    pub target_https: bool,
    /// The Authentik install whose outpost must let every request through first.
    #[serde(skip)]
    pub authentik_id: Option<u64>,
    /// Someone asked for a sign-in in front of it. Unlike `authentik_id` this survives the
    /// Authentik, so a domain that lost it stays closed until the guard is taken away.
    #[default]
    pub guarded: bool,
    /// What the guard's provider and application are called in Authentik. Null for guards from
    /// before this was stored, whose name follows from the hostname alone.
    #[serde(skip)]
    pub guard_slug: Option<String>,
    /// The service whose outpost was last seen asking this domain's visitors to sign in: the
    /// Authentik itself. Only `support::guards` and whoever changes the guard write this.
    #[serde(skip)]
    pub guarded_by_id: Option<u64>,
    /// A domain that was open until now stays so while its first guard is set up, but not longer.
    #[serde(skip)]
    pub open_until: Option<Timestamp>,
    /// The `.internal` name the hub attached itself; removed only with its service.
    #[default]
    pub managed: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub service: BelongsTo<Option<Service>>,
    #[belongs_to]
    pub proxy: BelongsTo<Proxy>,
}

impl ServiceDomain {
    /// Who owns this domain's DNS records in `managed_dns_records`.
    pub fn dns_owner(&self) -> String {
        format!("domain:{}", self.id)
    }

    pub fn is_guarded(&self) -> bool {
        self.guarded || self.authentik_id.is_some()
    }

    /// The names to open a service by, the one that opens in most places first.
    pub fn by_reach(domains: &mut [Self]) {
        domains.sort_by_key(|domain| {
            let place = ["public", "lan", "internal"]
                .iter()
                .position(|scope| *scope == domain.scope);
            (place.unwrap_or(usize::MAX), domain.managed, domain.hostname.clone())
        });
    }

    /// Shows the container's port as the Compose file has it now. The stored one counts only while
    /// the file doesn't publish `port`.
    pub fn follow_compose(&mut self, published: &[Published]) {
        let protocol = Protocol::parse(&self.protocol).unwrap_or(Protocol::Http);
        if self.service_id.is_some()
            && let Some(port) = container_behind(published, self.port, protocol)
        {
            self.container_port = Some(i64::from(port));
        }
    }

    pub fn scope_kind(&self) -> hub_ops::proxy::Scope {
        hub_ops::proxy::Scope::parse(&self.scope).unwrap_or(hub_ops::proxy::Scope::Public)
    }
}

crate::models::public_id!(ServiceDomain);
