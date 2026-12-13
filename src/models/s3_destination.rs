use laravel::crypt::Encrypted;
use laravel::model::{BelongsTo, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::Server;
use crate::support::s3::{Bucket, S3Error};

/// Where backups go. Lower `priority` is written first; every destination gets a copy.
#[model(route_key = "uuid", hooks)]
pub struct S3Destination {
    #[serde(skip)]
    pub id: u64,
    pub uuid: Uuid,
    pub name: String,
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub access_key: String,
    #[serde(skip)]
    pub secret_key: Encrypted<String>,
    #[default]
    pub path_style: bool,
    #[default]
    pub priority: i64,
    /// The managed server the S3 runs on, when the hub knows it...
    pub server_id: Option<u64>,
    #[default]
    pub status: String,
    pub status_detail: Option<String>,
    pub checked_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub server: BelongsTo<Option<Server>>,
}

impl S3Destination {
    /// Every destination in the order a backup writes to them.
    pub async fn by_priority() -> laravel::Result<Vec<Self>> {
        S3Destination::query()
            .order_by(S3Destination::priority.asc())
            .order_by(S3Destination::id.asc())
            .get()
            .await
    }

    pub fn client(&self) -> Result<Bucket, S3Error> {
        Bucket::new(
            &self.endpoint,
            self.path_style,
            &self.bucket,
            &self.region,
            &self.access_key,
            &self.secret_key,
        )
    }

    /// A copy kept on the machine that holds the original is lost together with it.
    pub fn is_on(&self, server: Option<&Server>) -> bool {
        match server {
            Some(server) => {
                let host = endpoint_host(&self.endpoint);
                self.server_id == Some(server.id)
                    || host == Some(server.host.as_str())
                    || (host.is_some() && host == server.wg_address.as_deref())
            }
            None => self.server_id.is_none() && self.is_loopback(),
        }
    }

    pub fn is_loopback(&self) -> bool {
        matches!(endpoint_host(&self.endpoint), Some(host) if host == "localhost" || host == "::1" || host.starts_with("127."))
    }
}

/// The host of an endpoint URL, without brackets or port.
pub fn endpoint_host(endpoint: &str) -> Option<&str> {
    let rest = endpoint.split_once("://")?.1;
    let authority = rest.split(['/', '?']).next()?;

    match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next(),
        None => authority.split(':').next(),
    }
}

crate::models::public_id!(S3Destination);
