//! The hub's certificates. Local names (WireGuard-only and LAN) are signed by the hub's own
//! authority, which a device trusts once. Names in a connected DNS zone get wildcards from
//! Let's Encrypt over DNS-01, issued here so the DNS token never leaves the hub.

use std::time::Duration;

use instant_acme::{
    Account, AccountCredentials, AuthorizationStatus, ChallengeType, Identifier, NewAccount, NewOrder, OrderStatus,
    RetryPolicy,
};
use laravel::db;
use laravel::model::{create, update};
use laravel::time::Timestamp;
use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, GeneralSubtree, IsCa,
    Issuer, KeyPair, KeyUsagePurpose, NameConstraints,
};
use time::OffsetDateTime;

use crate::models::{Certificate, DnsProvider, Proxy};
use crate::support::dns::{self, RecordInput, Zone};

/// The only suffixes the hub's authority can sign. Its name constraints say so, so a device
/// that trusts it still refuses anything it would sign for a real domain.
pub const LOCAL_SUFFIXES: [&str; 4] = ["internal", "lan", "home.arpa", "home"];

const AUTHORITY: &str = "authority";
const ACCOUNT: &str = "acme-account";
const LOCAL_DAYS: i64 = 397;

pub fn is_local_name(hostname: &str) -> bool {
    LOCAL_SUFFIXES
        .iter()
        .any(|suffix| hostname.ends_with(&format!(".{suffix}")))
}

/// The hub's authority, created the first time anything asks for it.
pub async fn authority() -> laravel::Result<Certificate> {
    if let Some(authority) = Certificate::named(AUTHORITY).await? {
        return Ok(authority);
    }
    let (cert_pem, key_pem, expires_at) = new_authority().map_err(|e| laravel::Error::msg(e.to_string()))?;

    let created = create!(Certificate {
        name: AUTHORITY,
        kind: "authority",
        domains: LOCAL_SUFFIXES.join(","),
        cert_pem: cert_pem,
        key_pem: key_pem,
        expires_at: Some(expires_at),
    })
    .await;
    match created {
        // Another request made it since the check above, and everyone must use the same one...
        Err(error) if db::is_unique_violation(&error) => Certificate::named(AUTHORITY).await?.ok_or(error),
        created => created,
    }
}

fn new_authority() -> Result<(String, String, Timestamp), rcgen::Error> {
    let mut params = CertificateParams::default();
    let mut name = DistinguishedName::new();
    name.push(DnType::CommonName, "Rizzy Hub local authority");
    name.push(DnType::OrganizationName, "Rizzy Hub");
    params.distinguished_name = name;
    params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    params.name_constraints = Some(NameConstraints {
        permitted_subtrees: LOCAL_SUFFIXES
            .iter()
            .map(|suffix| GeneralSubtree::DnsName((*suffix).to_owned()))
            .collect(),
        excluded_subtrees: Vec::new(),
    });
    let now = OffsetDateTime::now_utc();
    params.not_before = now - time::Duration::days(1);
    params.not_after = now + time::Duration::days(3650);

    let key = KeyPair::generate()?;
    let cert = params.self_signed(&key)?;

    Ok((cert.pem(), key.serialize_pem(), timestamp(params.not_after)))
}

/// A certificate for exactly these names, signed by the authority.
pub fn sign_local(authority: &Certificate, names: &[String]) -> Result<(String, String, Timestamp), rcgen::Error> {
    let ca_key = KeyPair::from_pem(&authority.key_pem)?;
    let issuer = Issuer::from_ca_cert_pem(&authority.cert_pem, ca_key)?;

    let mut params = CertificateParams::new(names.to_vec())?;
    params
        .distinguished_name
        .push(DnType::CommonName, names.first().cloned().unwrap_or_default());
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    let now = OffsetDateTime::now_utc();
    params.not_before = now - time::Duration::days(1);
    params.not_after = now + time::Duration::days(LOCAL_DAYS);

    let key = KeyPair::generate()?;
    let cert = params.signed_by(&key, &issuer)?;

    Ok((cert.pem(), key.serialize_pem(), timestamp(params.not_after)))
}

/// The certificates a proxy serves for its local names, each signed again when its names change
/// or it gets close to expiring. LAN names share one; every `.internal` name gets its own,
/// because Traefik picks a certificate before any router checks the client, and a shared one
/// would list every WireGuard-only name to whoever asks the LAN address for one of them.
pub async fn local(proxy_id: u64, names: &[String]) -> laravel::Result<Vec<Certificate>> {
    let (internal, lan): (Vec<String>, Vec<String>) =
        names.iter().cloned().partition(|name| name.ends_with(".internal"));
    let mut wanted = Vec::new();
    if !lan.is_empty() {
        wanted.push((format!("local:{proxy_id}"), lan));
    }
    for name in internal {
        wanted.push((format!("local:{proxy_id}:{name}"), vec![name]));
    }

    for stale in Certificate::query().filter(Certificate::kind.eq("local")).get().await? {
        if stale.proxy_id() == Some(proxy_id) && !wanted.iter().any(|(name, _)| *name == stale.name) {
            stale.delete().await?;
        }
    }

    let mut signed = Vec::new();
    for (name, names) in wanted {
        signed.push(sign_named(&name, &names).await?);
    }

    Ok(signed)
}

/// Drops what was signed for proxies that are gone, which nothing would ever sign again.
pub async fn forget_orphans() -> laravel::Result<()> {
    // Certificates first, so a proxy installed in between isn't taken for one that is gone.
    let certificates = Certificate::query().filter(Certificate::kind.eq("local")).get().await?;
    let proxies: Vec<u64> = Proxy::query().pluck(Proxy::id).await?;
    for certificate in certificates {
        if certificate.proxy_id().is_none_or(|id| !proxies.contains(&id)) {
            certificate.delete().await?;
        }
    }

    Ok(())
}

async fn sign_named(name: &str, names: &[String]) -> laravel::Result<Certificate> {
    let existing = Certificate::named(name).await?;
    let domains = names.join(",");
    if let Some(existing) = &existing
        && existing.domains == domains
        && existing.is_fresh()
    {
        return Ok(existing.clone());
    }

    let authority = authority().await?;
    let (cert_pem, key_pem, expires_at) =
        sign_local(&authority, names).map_err(|e| laravel::Error::msg(e.to_string()))?;
    match existing {
        Some(mut existing) => {
            update!(existing {
                domains: domains,
                cert_pem: cert_pem,
                key_pem: key_pem,
                expires_at: Some(expires_at),
            })
            .await?;
            Ok(existing)
        }
        None => Ok(create!(Certificate {
            name: name,
            kind: "local",
            domains: domains,
            cert_pem: cert_pem,
            key_pem: key_pem,
            expires_at: Some(expires_at),
        })
        .await?),
    }
}

/// The name a wildcard covers for a hostname in `zone`: the zone itself for the apex and its
/// direct children, the parent for anything deeper (`a.b.example.com` → `b.example.com`).
pub fn wildcard_base(hostname: &str, zone: &str) -> String {
    if hostname == zone {
        return zone.to_owned();
    }
    hostname
        .split_once('.')
        .map_or_else(|| zone.to_owned(), |(_, parent)| parent.to_owned())
}

pub fn wildcard_name(base: &str) -> String {
    format!("*.{base}")
}

/// The stored wildcard for `base`, if it was issued and hasn't expired.
pub async fn wildcard(base: &str) -> laravel::Result<Option<Certificate>> {
    Ok(Certificate::named(&wildcard_name(base))
        .await?
        .filter(|c| !c.cert_pem.is_empty() && c.expires_at.is_some_and(|e| e > Timestamp::now())))
}

/// Asks Let's Encrypt for `*.base` and `base`, answering the DNS-01 challenge with TXT records
/// in the zone, then stores the result. Failures are stored on the row for the domains page.
pub async fn issue_wildcard(
    directory: &str,
    provider: &DnsProvider,
    zone: &Zone,
    base: &str,
) -> laravel::Result<Result<(), String>> {
    let name = wildcard_name(base);
    let mut row = match Certificate::named(&name).await? {
        Some(row) => row,
        None => {
            create!(Certificate {
                name: &name,
                kind: "wildcard",
                domains: format!("{name},{base}"),
                cert_pem: "",
                key_pem: "",
            })
            .await?
        }
    };

    let owner = format!("certificate:{}", row.id);
    let outcome = order(directory, provider, zone, base, &owner).await;
    dns::release_all(&owner).await?;

    match outcome {
        Ok((cert_pem, key_pem)) => {
            let expires_at = expiry(&cert_pem);
            update!(row {
                cert_pem: cert_pem,
                key_pem: key_pem,
                expires_at: expires_at,
                error: None,
            })
            .await?;
            Ok(Ok(()))
        }
        Err(error) => {
            update!(row {
                error: Some(error.clone())
            })
            .await?;
            Ok(Err(error))
        }
    }
}

async fn order(
    directory: &str,
    provider: &DnsProvider,
    zone: &Zone,
    base: &str,
    owner: &str,
) -> Result<(String, String), String> {
    let account = account(directory).await?;
    let identifiers = [Identifier::Dns(wildcard_name(base)), Identifier::Dns(base.to_owned())];
    let mut order = account
        .new_order(&NewOrder::new(&identifiers))
        .await
        .map_err(|e| format!("Let's Encrypt refused the order: {e}"))?;

    let mut values = Vec::new();
    let mut authorizations = order.authorizations();
    while let Some(authz) = authorizations.next().await {
        let mut authz = authz.map_err(|e| e.to_string())?;
        if authz.status == AuthorizationStatus::Valid {
            continue;
        }
        let challenge = authz
            .challenge(ChallengeType::Dns01)
            .ok_or("Let's Encrypt offered no DNS challenge")?;
        values.push(challenge.key_authorization().dns_value());
    }

    for value in &values {
        let record = RecordInput {
            record_type: "TXT".into(),
            name: format!("_acme-challenge.{base}"),
            content: value.clone(),
            ttl: 60,
            proxied: false,
            priority: None,
            srv: None,
            comment: None,
        };
        dns::claim(provider, zone, &record, owner)
            .await
            .map_err(|e| format!("Couldn't create the challenge record: {e}"))?;
    }
    if !values.is_empty() {
        tokio::time::sleep(Duration::from_secs(20)).await;
    }

    let mut authorizations = order.authorizations();
    while let Some(authz) = authorizations.next().await {
        let mut authz = authz.map_err(|e| e.to_string())?;
        if authz.status == AuthorizationStatus::Valid {
            continue;
        }
        if let Some(mut challenge) = authz.challenge(ChallengeType::Dns01) {
            challenge.set_ready().await.map_err(|e| e.to_string())?;
        }
    }

    let retries = RetryPolicy::default().timeout(Duration::from_secs(180));
    let status = order.poll_ready(&retries).await.map_err(|e| e.to_string())?;
    if status != OrderStatus::Ready {
        return Err(format!("Let's Encrypt didn't accept the challenge ({status:?})"));
    }
    let key_pem = order.finalize().await.map_err(|e| e.to_string())?;
    let cert_pem = order.poll_certificate(&retries).await.map_err(|e| e.to_string())?;

    Ok((cert_pem, key_pem))
}

/// The hub's Let's Encrypt account, registered on first use.
async fn account(directory: &str) -> Result<Account, String> {
    let stored = Certificate::named(ACCOUNT).await.map_err(|e| e.to_string())?;
    if let Some(stored) = stored
        && let Ok(credentials) = serde_json::from_str::<AccountCredentials>(&stored.key_pem)
    {
        return Account::builder()
            .map_err(|e| e.to_string())?
            .from_credentials(credentials)
            .await
            .map_err(|e| e.to_string());
    }

    let new = NewAccount {
        contact: &[],
        terms_of_service_agreed: true,
        only_return_existing: false,
    };
    let (account, credentials) = Account::builder()
        .map_err(|e| e.to_string())?
        .create(&new, directory.to_owned(), None)
        .await
        .map_err(|e| format!("Couldn't register with Let's Encrypt: {e}"))?;
    let credentials = serde_json::to_string(&credentials).map_err(|e| e.to_string())?;
    create!(Certificate {
        name: ACCOUNT,
        kind: "account",
        domains: "",
        cert_pem: "",
        key_pem: credentials,
    })
    .await
    .map_err(|e| e.to_string())?;

    Ok(account)
}

/// When the first certificate in a PEM chain expires.
fn expiry(cert_pem: &str) -> Option<Timestamp> {
    let (_, pem) = x509_parser::pem::parse_x509_pem(cert_pem.as_bytes()).ok()?;
    let cert = pem.parse_x509().ok()?;

    Timestamp::from_second(cert.validity().not_after.timestamp()).ok()
}

fn timestamp(at: OffsetDateTime) -> Timestamp {
    Timestamp::from_second(at.unix_timestamp()).unwrap_or_else(|_| Timestamp::now())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcards_cover_the_hostname_level() {
        assert_eq!(wildcard_base("example.com", "example.com"), "example.com");
        assert_eq!(wildcard_base("www.example.com", "example.com"), "example.com");
        assert_eq!(wildcard_base("a.sub.example.com", "example.com"), "sub.example.com");
        assert_eq!(wildcard_base("x.a.sub.example.com", "example.com"), "a.sub.example.com");
    }

    #[test]
    fn only_local_suffixes_count_as_local() {
        assert!(is_local_name("mail.lan"));
        assert!(is_local_name("abc123.home-blog.internal"));
        assert!(is_local_name("nas.home.arpa"));
        assert!(!is_local_name("mail.example.com"));
        assert!(!is_local_name("lan"));
        assert!(!is_local_name("evil-lan"));
    }
}
