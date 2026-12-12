//! A small S3 client: requests are presigned with `rusty-s3` and sent with Laravel's HTTP client,
//! so tests can fake every call.

use std::time::Duration;

use laravel::http::client;
use rusty_s3::{Bucket as Location, Credentials, S3Action, UrlStyle};
use url::Url;

const SIGNATURE_LIFETIME: Duration = Duration::from_secs(300);
const CHECK_OBJECT: &str = ".rizzy-hub-check";

/// One bucket on one S3-compatible endpoint, with the keys to write to it.
pub struct Bucket {
    location: Location,
    credentials: Credentials,
}

#[derive(Debug, thiserror::Error)]
pub enum S3Error {
    #[error("invalid endpoint: {0}")]
    Endpoint(String),
    #[error("could not reach the endpoint: {0}")]
    Unreachable(String),
    #[error("{action} was refused with HTTP {status}: {reason}")]
    Refused {
        action: &'static str,
        status: u16,
        reason: String,
    },
}

impl Bucket {
    pub fn new(
        endpoint: &str,
        path_style: bool,
        name: &str,
        region: &str,
        access_key: &str,
        secret_key: &str,
    ) -> Result<Self, S3Error> {
        let endpoint = Url::parse(endpoint).map_err(|error| S3Error::Endpoint(error.to_string()))?;
        let style = if path_style {
            UrlStyle::Path
        } else {
            UrlStyle::VirtualHost
        };
        let location = Location::new(endpoint, style, name.to_owned(), region.to_owned())
            .map_err(|error| S3Error::Endpoint(error.to_string()))?;

        Ok(Self {
            location,
            credentials: Credentials::new(access_key, secret_key),
        })
    }

    /// Proves the keys can write and delete in the bucket, which is all a backup needs.
    pub async fn check(&self) -> Result<(), S3Error> {
        self.put(CHECK_OBJECT, b"ok".to_vec()).await?;
        self.delete(CHECK_OBJECT).await
    }

    pub async fn put(&self, key: &str, body: Vec<u8>) -> Result<(), S3Error> {
        let url = self
            .location
            .put_object(Some(&self.credentials), key)
            .sign(SIGNATURE_LIFETIME);
        let response = client::put(url.as_str())
            .body(body, "application/octet-stream")
            .await
            .map_err(|error| S3Error::Unreachable(error.to_string()))?;

        refused("Upload", response.status().as_u16(), &response.text())
    }

    pub async fn delete(&self, key: &str) -> Result<(), S3Error> {
        let url = self
            .location
            .delete_object(Some(&self.credentials), key)
            .sign(SIGNATURE_LIFETIME);
        let response = client::delete(url.as_str())
            .await
            .map_err(|error| S3Error::Unreachable(error.to_string()))?;

        refused("Delete", response.status().as_u16(), &response.text())
    }
}

fn refused(action: &'static str, status: u16, body: &str) -> Result<(), S3Error> {
    if (200..300).contains(&status) {
        return Ok(());
    }

    Err(S3Error::Refused {
        action,
        status,
        reason: error_reason(body),
    })
}

/// S3 errors are XML with a `<Code>` and a `<Message>`; that pair is all a person needs to see...
fn error_reason(body: &str) -> String {
    let tag = |name: &str| {
        let open = format!("<{name}>");
        let start = body.find(&open)? + open.len();
        let end = body[start..].find(&format!("</{name}>"))? + start;
        Some(body[start..end].trim().to_owned())
    };

    match (tag("Code"), tag("Message")) {
        (Some(code), Some(message)) => format!("{code}: {message}"),
        (Some(code), None) => code,
        _ if body.trim().is_empty() => "no details".into(),
        _ => body.chars().take(200).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s3_error_xml_becomes_a_short_reason() {
        let body =
            "<?xml version=\"1.0\"?><Error><Code>AccessDenied</Code><Message>Forbidden: no write</Message></Error>";

        assert_eq!(error_reason(body), "AccessDenied: Forbidden: no write");
        assert_eq!(error_reason(""), "no details");
    }

    #[test]
    fn path_style_keeps_the_bucket_in_the_path() {
        let bucket = Bucket::new("http://10.0.0.5:3900", true, "backups", "garage", "GK1", "secret").unwrap();
        let url = bucket.location.put_object(None, "x").sign(SIGNATURE_LIFETIME);

        assert_eq!(url.host_str(), Some("10.0.0.5"));
        assert!(url.path().starts_with("/backups/x"));
    }
}
