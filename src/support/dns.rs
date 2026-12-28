//! DNS hosts behind one set of calls. Cloudflare is the only one wired up; Hostinger and
//! Namecheap are listed so the panel and the database already know about them.

mod cloudflare;

use laravel::cache;
use laravel::model::create;
use laravel::time::ToSpan;
use serde::{Deserialize, Serialize};

use crate::models::{DnsProvider, ManagedDnsRecord};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderKind {
    Cloudflare,
    Hostinger,
    Namecheap,
}

impl ProviderKind {
    pub const ALL: [Self; 3] = [Self::Cloudflare, Self::Hostinger, Self::Namecheap];

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.slug() == value)
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::Cloudflare => "cloudflare",
            Self::Hostinger => "hostinger",
            Self::Namecheap => "namecheap",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Cloudflare => "Cloudflare",
            Self::Hostinger => "Hostinger",
            Self::Namecheap => "Namecheap",
        }
    }

    pub fn is_supported(self) -> bool {
        self == Self::Cloudflare
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DnsError {
    #[error("{0} isn't supported yet.")]
    Unsupported(&'static str),
    #[error("{0}")]
    Api(String),
    /// The account doesn't take the hub's token, for this or for anything.
    #[error("{0}")]
    Refused(String),
    #[error("Couldn't reach the DNS provider: {0}")]
    Http(#[from] laravel::http::client::Error),
}

/// The record types the panel can create and edit. Anything else is listed read-only.
pub const EDITABLE_TYPES: [&str; 6] = ["A", "AAAA", "CNAME", "TXT", "MX", "SRV"];

/// Cloudflare only proxies HTTP(S) traffic, which only these types can point at...
pub const PROXIABLE_TYPES: [&str; 3] = ["A", "AAAA", "CNAME"];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Zone {
    pub id: String,
    pub name: String,
    pub status: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Record {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub record_type: String,
    #[serde(default)]
    pub content: String,
    pub ttl: u32,
    #[serde(default)]
    pub proxied: bool,
    #[serde(default)]
    pub proxiable: bool,
    pub priority: Option<u16>,
    pub data: Option<serde_json::Value>,
    pub comment: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Srv {
    pub priority: u16,
    pub weight: u16,
    pub port: u16,
    pub target: String,
}

/// What to write. `name` may be relative (`web`, `@`); it is qualified against the zone.
#[derive(Clone, Debug)]
pub struct RecordInput {
    pub record_type: String,
    pub name: String,
    pub content: String,
    pub ttl: u32,
    pub proxied: bool,
    pub priority: Option<u16>,
    pub srv: Option<Srv>,
    pub comment: Option<String>,
}

impl RecordInput {
    pub fn is_proxiable(&self) -> bool {
        PROXIABLE_TYPES.contains(&self.record_type.as_str())
    }
}

/// Checks that a token can list zones before it is saved.
pub async fn verify(kind: ProviderKind, token: &str) -> Result<usize, DnsError> {
    Ok(api(kind, token)?.zones().await?.len())
}

pub async fn zones(provider: &DnsProvider) -> Result<Vec<Zone>, DnsError> {
    let zones = api_for(provider)?.zones().await?;
    let names = zones
        .iter()
        .map(|zone| (name_key(provider, &zone.id), zone.name.as_str()));
    if let Err(error) = cache::put_many(names, 365.days()).await {
        tracing::warn!(%error, "Couldn't keep the names of the DNS zones");
    }
    if let Err(error) = cache::put(&zones_key(provider), &zones, 365.days()).await {
        tracing::warn!(%error, "Couldn't keep the list of the DNS zones");
    }

    Ok(zones)
}

/// A domain somebody added by connecting its DNS account.
#[derive(Clone, Debug, Serialize)]
pub struct AddedDomain {
    pub name: String,
    pub cloudflare: bool,
    /// Its registrar points at the account's name servers.
    pub active: bool,
    /// From the last time its account answered, because it doesn't now.
    pub remembered: bool,
}

/// An account that didn't answer, and whether its domains are known from before.
#[derive(Clone, Debug, Serialize)]
pub struct UnreadAccount {
    pub account: String,
    pub remembered: bool,
    /// It answered that the hub's token is no good, so asking again doesn't help.
    pub refused: bool,
}

impl UnreadAccount {
    fn new(provider: &DnsProvider, error: &DnsError, remembered: bool) -> Self {
        Self {
            account: provider.name.clone(),
            remembered,
            refused: matches!(error, DnsError::Refused(_)),
        }
    }

    /// What it did, as the first half of a sentence.
    pub fn did(&self) -> String {
        if self.refused {
            format!("{} refused the hub's token", self.account)
        } else {
            format!("{} did not answer", self.account)
        }
    }

    /// What helps.
    pub fn way_out(&self) -> &'static str {
        if self.refused {
            "Connect it again with a new one under Public DNS in Network."
        } else {
            "Try again."
        }
    }
}

#[derive(Debug, Serialize)]
pub struct AddedDomains {
    pub domains: Vec<AddedDomain>,
    pub unread: Vec<UnreadAccount>,
}

/// Every domain of the connected DNS accounts. An account that doesn't answer is asked for what
/// it said last.
pub async fn added_domains() -> laravel::Result<AddedDomains> {
    let (mut domains, mut unread) = (Vec::<AddedDomain>::new(), Vec::new());
    for provider in DnsProvider::query().order_by(DnsProvider::name.asc()).get().await? {
        let kind = provider.provider_kind();
        if !kind.is_supported() {
            continue;
        }
        let (zones, remembered) = match zones(&provider).await {
            Ok(zones) => (zones, false),
            Err(error) => {
                let known: Option<Vec<Zone>> = cache::get(&zones_key(&provider)).await.unwrap_or_default();
                unread.push(UnreadAccount::new(&provider, &error, known.is_some()));
                (known.unwrap_or_default(), true)
            }
        };
        domains.extend(zones.into_iter().map(|zone| AddedDomain {
            name: zone.name,
            cloudflare: kind == ProviderKind::Cloudflare,
            active: zone.status == "active",
            remembered,
        }));
    }
    // Two accounts may see one domain: the answer that is certain and active stands...
    domains.sort_by(|a, b| (&a.name, a.remembered, !a.active).cmp(&(&b.name, b.remembered, !b.active)));
    domains.dedup_by(|later, kept| later.name == kept.name);

    Ok(AddedDomains { domains, unread })
}

/// The zone that holds a name with its account, or the account that couldn't be read when none of
/// the others holds it.
pub type FoundZone = Result<Option<(DnsProvider, Zone)>, UnreadAccount>;

/// The connected zone with the longest name the hostname falls under. Of two accounts that have it,
/// the one `added_domains` shows: a record in a zone that isn't active answers nobody.
pub async fn find_zone(hostname: &str) -> laravel::Result<FoundZone> {
    let mut best: Option<(DnsProvider, Zone)> = None;
    let mut silent = None;

    for provider in DnsProvider::query().order_by(DnsProvider::name.asc()).get().await? {
        if !provider.provider_kind().is_supported() {
            continue;
        }
        let zones = match zones(&provider).await {
            Ok(zones) => zones,
            Err(error) => {
                silent.get_or_insert(UnreadAccount::new(&provider, &error, false));
                continue;
            }
        };
        for zone in zones {
            let rank = |zone: &Zone| (zone.name.len(), zone.status == "active");
            let better = best.as_ref().is_none_or(|(_, b)| rank(&zone) > rank(b));
            if holds(&zone.name, hostname) && better {
                best = Some((provider.clone(), zone));
            }
        }
    }

    Ok(match (best, silent) {
        (None, Some(account)) => Err(account),
        (best, _) => Ok(best),
    })
}

/// The zone that could answer a name and doesn't yet: no address stands there for it, nor one for
/// every name around it. `None` when somebody made one, or no connected zone holds the name.
pub async fn zone_without(hostname: &str) -> laravel::Result<FoundZone> {
    let (provider, zone) = match find_zone(hostname).await? {
        Ok(Some(found)) => found,
        other => return Ok(other),
    };
    let records = match records(&provider, &zone).await {
        Ok(records) => records,
        Err(error) => return Ok(Err(UnreadAccount::new(&provider, &error, false))),
    };
    let answers = |record: &Record| {
        let name = record.name.to_lowercase();
        PROXIABLE_TYPES.contains(&record.record_type.as_str())
            && match name.strip_prefix("*.") {
                Some(parent) => parent != hostname && holds(parent, hostname),
                None => name == hostname,
            }
    };

    Ok(Ok((!records.iter().any(answers)).then_some((provider, zone))))
}

fn zones_key(provider: &DnsProvider) -> String {
    format!("dns-zones:{}", provider.id)
}

/// What a zone was called when its account was last read, for a page whose provider doesn't answer.
pub async fn last_name(provider: &DnsProvider, zone_id: &str) -> Option<String> {
    cache::get(&name_key(provider, zone_id)).await.unwrap_or_default()
}

fn name_key(provider: &DnsProvider, zone_id: &str) -> String {
    format!("dns-zone:{}:{zone_id}", provider.id)
}

pub async fn zone(provider: &DnsProvider, zone_id: &str) -> Result<Zone, DnsError> {
    api_for(provider)?.zone(zone_id).await
}

pub async fn records(provider: &DnsProvider, zone: &Zone) -> Result<Vec<Record>, DnsError> {
    api_for(provider)?.records(&zone.id).await
}

pub async fn create_record(provider: &DnsProvider, zone: &Zone, input: &RecordInput) -> Result<Record, DnsError> {
    api_for(provider)?.create(&zone.id, &qualified(input, zone)).await
}

pub async fn update_record(
    provider: &DnsProvider,
    zone: &Zone,
    record_id: &str,
    input: &RecordInput,
) -> Result<Record, DnsError> {
    api_for(provider)?
        .update(&zone.id, record_id, &qualified(input, zone))
        .await
}

pub async fn delete_record(provider: &DnsProvider, zone_id: &str, record_id: &str) -> Result<(), DnsError> {
    api_for(provider)?.delete(zone_id, record_id).await
}

/// Creates a record on behalf of `owner` (e.g. `project:12`) and remembers it, so manual
/// edits in the panel can't clobber it and the owner can remove exactly what it made.
pub async fn claim(
    provider: &DnsProvider,
    zone: &Zone,
    input: &RecordInput,
    owner: &str,
) -> laravel::Result<ManagedDnsRecord> {
    let mut input = input.clone();
    input.comment = Some(owner_comment(owner));

    let record = create_record(provider, zone, &input).await?;

    create!(ManagedDnsRecord {
        dns_provider: provider,
        zone_id: &zone.id,
        record_id: &record.id,
        name: &record.name,
        record_type: &record.record_type,
        owner: owner,
    })
    .await
}

/// Changes a record the hub keeps, or makes it again when somebody removed it at the provider.
pub async fn renew(
    managed: ManagedDnsRecord,
    provider: &DnsProvider,
    zone: &Zone,
    input: &RecordInput,
) -> laravel::Result<()> {
    let Err(error) = update_record(provider, zone, &managed.record_id, input).await else {
        return Ok(());
    };
    if !provider_lost_it(provider, &managed).await {
        return Err(error.into());
    }
    claim(provider, zone, input, &managed.owner).await?;

    managed.delete().await
}

/// Deletes a hub-owned record at the provider, then forgets it. Already gone is fine.
pub async fn release(managed: ManagedDnsRecord) -> laravel::Result<()> {
    if let Some(provider) = DnsProvider::find(managed.dns_provider_id).await?
        && let Err(error) = delete_record(&provider, &managed.zone_id, &managed.record_id).await
        && !provider_lost_it(&provider, &managed).await
    {
        return Err(error.into());
    }

    managed.delete().await?;

    Ok(())
}

/// Releases every record an owner holds, e.g. when a project is deleted.
pub async fn release_all(owner: &str) -> laravel::Result<()> {
    let records = ManagedDnsRecord::query()
        .filter(ManagedDnsRecord::owner.eq(owner))
        .get()
        .await?;

    for managed in records {
        release(managed).await?;
    }

    Ok(())
}

pub fn owner_comment(owner: &str) -> String {
    format!("Managed by Rizzy Hub ({owner})").chars().take(100).collect()
}

/// Whether `hostname` is `domain` or a name under it.
pub fn holds(domain: &str, hostname: &str) -> bool {
    hostname
        .strip_suffix(domain)
        .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
}

/// `@` and empty mean the apex; anything not already ending in the zone gets it appended.
pub fn qualify(name: &str, zone: &str) -> String {
    let name = name.trim().trim_end_matches('.').to_lowercase();

    if name.is_empty() || name == "@" || name == zone {
        zone.to_owned()
    } else if name.ends_with(&format!(".{zone}")) {
        name
    } else {
        format!("{name}.{zone}")
    }
}

/// Proxied records always use Cloudflare's automatic TTL...
fn qualified(input: &RecordInput, zone: &Zone) -> RecordInput {
    let proxied = input.proxied && input.is_proxiable();

    RecordInput {
        name: qualify(&input.name, &zone.name),
        proxied,
        ttl: if proxied { 1 } else { input.ttl },
        ..input.clone()
    }
}

async fn provider_lost_it(provider: &DnsProvider, managed: &ManagedDnsRecord) -> bool {
    let Ok(api) = api_for(provider) else {
        return false;
    };

    matches!(api.record(&managed.zone_id, &managed.record_id).await, Ok(None))
}

fn api_for(provider: &DnsProvider) -> Result<cloudflare::Api<'_>, DnsError> {
    api(provider.provider_kind(), &provider.token)
}

/// One provider for now; when a second one lands this becomes an enum over clients...
fn api(kind: ProviderKind, token: &str) -> Result<cloudflare::Api<'_>, DnsError> {
    match kind {
        ProviderKind::Cloudflare => Ok(cloudflare::Api::new(token)),
        other => Err(DnsError::Unsupported(other.label())),
    }
}

#[cfg(test)]
mod tests {
    use super::qualify;

    #[test]
    fn names_are_qualified_against_the_zone() {
        assert_eq!(qualify("@", "example.com"), "example.com");
        assert_eq!(qualify("", "example.com"), "example.com");
        assert_eq!(qualify("web", "example.com"), "web.example.com");
        assert_eq!(qualify("Web.Example.com.", "example.com"), "web.example.com");
        assert_eq!(
            qualify("_minecraft._tcp.play", "example.com"),
            "_minecraft._tcp.play.example.com"
        );
    }
}
