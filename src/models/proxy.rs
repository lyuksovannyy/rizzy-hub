use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddrV4;

use laravel::db;
use laravel::model::{BelongsTo, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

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
    /// The name of that network, when another home uses the same addresses.
    pub home_network: Option<String>,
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
    /// Who is removing it. Only `support::proxy_removals` writes this.
    #[serde(skip)]
    pub remover: Option<String>,
    #[serde(skip)]
    pub remover_seen_at: Option<Timestamp>,
    /// What its server was told about guarded domains and middlewares. Only `support::proxies`
    /// writes this.
    #[serde(skip)]
    pub guards: Option<ToldGuards>,
    /// What of it something else holds. Only `support::proxies` writes this, after a push.
    #[serde(skip)]
    pub off_wireguard: Option<HeldPorts>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub server: BelongsTo<Server>,
}

/// Raw domains, by id, that a proxy had to leave to something else.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, db::Json)]
pub struct HeldPorts {
    /// Its own, whose port on its WireGuard address leads elsewhere, so other proxies must not
    /// pass anybody on to it.
    pub domains: Vec<u64>,
    /// Those of other proxies that it can't pass on, because their port is taken on its LAN side.
    #[serde(default)]
    pub relays: Vec<u64>,
    /// Its own that it has on its WireGuard address, with their port, since the last push it took.
    /// Others pass people on to these alone. `None` when that push didn't write it down yet.
    #[serde(default)]
    pub opened: Option<Vec<(u64, i64)>>,
}

/// One guarded domain as a proxy is told about it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToldGuard {
    pub domain: Uuid,
    /// Where it asks for the sign-in; without one the domain answers 503.
    pub asks: Option<Asked>,
}

/// What a proxy asks for the sign-in: an Authentik or one of its outposts, by its service's id,
/// and where that answers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asked {
    #[serde(rename = "authentik")]
    pub service: u64,
    pub address: SocketAddrV4,
}

/// The database says what a proxy should do; this says what its server does. A push that failed
/// may have arrived all the same, so both answers count until one gets through.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, db::Json)]
pub struct ToldGuards {
    /// The guards of the last configuration the server took; `None` when nobody knows of one.
    pub taken: Option<Vec<ToldGuard>>,
    /// Those of every different one sent since, none of which was confirmed.
    pub tried: Option<Vec<ToldGuard>>,
    /// What stands in front of each domain that has middlewares, as a fingerprint. `None` once a push
    /// that changes it was sent and not confirmed: the server may have either.
    #[serde(default)]
    pub rules: BTreeMap<Uuid, Option<String>>,
}

impl ToldGuards {
    /// The guards the server has for certain.
    pub fn settled(&self) -> Option<&[ToldGuard]> {
        match &self.tried {
            None => self.taken.as_deref(),
            Some(_) => None,
        }
    }

    /// Everywhere the server may be asking right now.
    pub fn asked(&self) -> impl Iterator<Item = &Asked> {
        [&self.taken, &self.tried]
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|guard| guard.asks.as_ref())
    }

    /// Whether the server is known to have these middlewares in front of a domain.
    pub fn has_rules(&self, domain: Uuid, rules: Option<&str>) -> bool {
        self.rules.get(&domain).map(Option::as_deref) == rules.map(Some)
    }

    /// Before `guards` and `rules` are sent.
    pub fn trying(mut self, guards: &[ToldGuard], rules: &BTreeMap<Uuid, String>) -> Self {
        if self.settled() != Some(guards) {
            let tried = self.tried.get_or_insert_default();
            for guard in guards {
                if !tried.contains(guard) {
                    tried.push(guard.clone());
                }
            }
        }
        let domains: BTreeSet<Uuid> = self.rules.keys().chain(rules.keys()).copied().collect();
        for domain in domains {
            if !self.has_rules(domain, rules.get(&domain).map(String::as_str)) {
                self.rules.insert(domain, None);
            }
        }

        self
    }

    /// Once the server took `guards` and `rules`.
    pub fn took(guards: Vec<ToldGuard>, rules: BTreeMap<Uuid, String>) -> Self {
        Self {
            taken: Some(guards),
            tried: None,
            rules: rules.into_iter().map(|(domain, rules)| (domain, Some(rules))).collect(),
        }
    }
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
