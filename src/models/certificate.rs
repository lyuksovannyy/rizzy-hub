use laravel::crypt::Encrypted;
use laravel::model::model;
use laravel::time::{Timestamp, ToSpan};

/// A certificate the hub holds: its own authority, the one each proxy serves for local names,
/// a wildcard it got from Let's Encrypt, or the Let's Encrypt account itself.
#[model]
pub struct Certificate {
    pub id: u64,
    pub name: String,
    pub kind: String,
    /// Comma-separated names the certificate covers.
    pub domains: String,
    pub cert_pem: String,
    #[serde(skip)]
    pub key_pem: Encrypted<String>,
    pub expires_at: Option<Timestamp>,
    pub error: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl Certificate {
    pub async fn named(name: &str) -> laravel::Result<Option<Self>> {
        Self::query().filter(Self::name.eq(name)).first().await
    }

    /// The proxy a local certificate was signed for: `local:<proxy>` holds its LAN names,
    /// `local:<proxy>:<name>` one .internal name.
    pub fn proxy_id(&self) -> Option<u64> {
        self.name.strip_prefix("local:")?.split(':').next()?.parse().ok()
    }

    /// Valid for at least another 30 days, so renewing now isn't needed yet.
    pub fn is_fresh(&self) -> bool {
        !self.cert_pem.is_empty()
            && self
                .expires_at
                .is_some_and(|expires| expires > Timestamp::now() + (30 * 24).hours())
    }

    pub fn for_proxy(&self) -> hub_ops::proxy::Certificate {
        hub_ops::proxy::Certificate {
            cert_pem: self.cert_pem.clone(),
            key_pem: self.key_pem.to_string(),
        }
    }
}
