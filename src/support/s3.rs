//! A small S3 client: requests are presigned with `rusty-s3` and sent with Laravel's HTTP client,
//! so tests can fake every call.

use std::path::Path;
use std::time::Duration;

use laravel::http::client;
use laravel::stream::{BoxStream, TryStreamExt};
use rusty_s3::actions::CreateMultipartUpload;
use rusty_s3::{Bucket as Location, Credentials, S3Action, UrlStyle};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use url::Url;

use crate::support::operations;

const SIGNATURE_LIFETIME: Duration = Duration::from_secs(300);
const UNREACHABLE: &str = "could not reach the endpoint";
const CHECK_OBJECT: &str = ".rizzy-hub-check";

/// Each part of a large upload is held in memory while it is sent. S3 allows 10,000 parts,
/// so one object can be up to about 320 GiB...
pub const PART_SIZE: usize = 32 * 1024 * 1024;

/// A slow destination gets this long per request, which covers one part...
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// One bucket on one S3-compatible endpoint, with the keys to write to it.
pub struct Bucket {
    location: Location,
    credentials: Credentials,
}

/// An object on its way from the bucket.
pub struct Object {
    chunks: BoxStream<'static, Result<Vec<u8>, S3Error>>,
}

impl Object {
    /// The next bytes, or `None` at the end.
    pub async fn read(&mut self) -> Result<Option<Vec<u8>>, S3Error> {
        self.chunks.try_next().await
    }
}

#[derive(Debug, thiserror::Error)]
pub enum S3Error {
    #[error("invalid endpoint: {0}")]
    Endpoint(String),
    #[error("{UNREACHABLE}: {0}")]
    Unreachable(String),
    #[error("could not read or write the local file: {0}")]
    File(#[from] std::io::Error),
    #[error("unexpected answer to {0}")]
    Unexpected(&'static str),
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
            .timeout(REQUEST_TIMEOUT)
            .body(body, "application/octet-stream")
            .await
            .map_err(|error| unreachable(&error))?;

        refused("Upload", response.status().as_u16(), &response.text())
    }

    /// Uploads a file of any size, in parts when it is larger than one part, and returns its size.
    pub async fn upload(&self, key: &str, path: &Path) -> Result<u64, S3Error> {
        let size = tokio::fs::metadata(path).await?.len();
        self.upload_part_of(key, path, 0, size).await?;

        Ok(size)
    }

    /// `upload` for an object that is `size` bytes of a larger file, from `offset`.
    pub async fn upload_part_of(&self, key: &str, path: &Path, offset: u64, size: u64) -> Result<(), S3Error> {
        let mut file = tokio::fs::File::open(path).await?;
        file.seek(std::io::SeekFrom::Start(offset)).await?;
        let mut file = file.take(size);

        if size <= PART_SIZE as u64 {
            let mut body = Vec::with_capacity(size as usize);
            file.read_to_end(&mut body).await?;
            return self.put(key, body).await;
        }

        let upload_id = self.start_multipart(key).await?;
        let sent = self.send_parts(key, &upload_id, &mut file).await;
        if sent.is_err() {
            let url = self
                .location
                .abort_multipart_upload(Some(&self.credentials), key, &upload_id)
                .sign(SIGNATURE_LIFETIME);
            let _ = client::delete(url.as_str()).await;
        }

        sent
    }

    /// How large an object is, which also says that it is there.
    pub async fn size(&self, key: &str) -> Result<u64, S3Error> {
        let url = self
            .location
            .head_object(Some(&self.credentials), key)
            .sign(SIGNATURE_LIFETIME);
        let response = client::head(url.as_str()).await.map_err(|error| unreachable(&error))?;
        refused("Download", response.status().as_u16(), "")?;

        response
            .header("content-length")
            .and_then(|length| length.parse().ok())
            .ok_or(S3Error::Unexpected("asking for an object's size"))
    }

    /// Starts reading an object. The time a request gets counts for each chunk, so one that arrives
    /// slowly is no trouble.
    pub async fn stream(&self, key: &str) -> Result<Object, S3Error> {
        let url = self
            .location
            .get_object(Some(&self.credentials), key)
            .sign(SIGNATURE_LIFETIME);
        let response = client::get(url.as_str())
            .timeout(REQUEST_TIMEOUT)
            .stream()
            .await
            .map_err(|error| unreachable(&error))?;
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            let body = response
                .into_response()
                .await
                .map(|r| r.text().into_owned())
                .unwrap_or_default();
            refused("Download", status, &body)?;
            return Err(S3Error::Unexpected("a download"));
        }
        let chunks = response
            .chunks()
            .map_ok(|chunk| chunk.to_vec())
            .map_err(|error| unreachable(&error));

        Ok(Object {
            chunks: Box::pin(chunks),
        })
    }

    /// Downloads an object into a file without holding it in memory.
    pub async fn download(&self, key: &str, path: &Path) -> Result<u64, S3Error> {
        let mut object = self.stream(key).await?;
        let mut file = tokio::fs::File::create(path).await?;
        let mut written = 0;
        while let Some(chunk) = object.read().await? {
            file.write_all(&chunk).await?;
            written += chunk.len() as u64;
        }
        file.flush().await?;

        Ok(written)
    }

    async fn start_multipart(&self, key: &str) -> Result<String, S3Error> {
        let url = self
            .location
            .create_multipart_upload(Some(&self.credentials), key)
            .sign(SIGNATURE_LIFETIME);
        let response = client::post(url.as_str()).await.map_err(|error| unreachable(&error))?;
        refused("Upload", response.status().as_u16(), &response.text())?;

        let started = CreateMultipartUpload::parse_response(&response.text())
            .map_err(|_| S3Error::Unexpected("starting a multipart upload"))?;

        Ok(started.upload_id().to_owned())
    }

    async fn send_parts(&self, key: &str, upload_id: &str, file: &mut (impl AsyncRead + Unpin)) -> Result<(), S3Error> {
        let mut etags = Vec::new();
        let mut part = Vec::with_capacity(PART_SIZE);

        loop {
            part.clear();
            file.take(PART_SIZE as u64).read_to_end(&mut part).await?;
            if part.is_empty() {
                break;
            }

            let number = u16::try_from(etags.len() + 1).map_err(|_| S3Error::Unexpected("a file this large"))?;
            let url = self
                .location
                .upload_part(Some(&self.credentials), key, number, upload_id)
                .sign(SIGNATURE_LIFETIME);
            let response = client::put(url.as_str())
                .timeout(REQUEST_TIMEOUT)
                .body(part.clone(), "application/octet-stream")
                .await
                .map_err(|error| unreachable(&error))?;
            refused("Upload", response.status().as_u16(), &response.text())?;

            let etag = response
                .header("etag")
                .ok_or(S3Error::Unexpected("an uploaded part without an ETag"))?;
            etags.push(etag.to_owned());
        }

        let complete = self.location.complete_multipart_upload(
            Some(&self.credentials),
            key,
            upload_id,
            etags.iter().map(String::as_str),
        );
        let url = complete.sign(SIGNATURE_LIFETIME);
        let response = client::post(url.as_str())
            .body(complete.body().into_bytes(), "application/xml")
            .await
            .map_err(|error| unreachable(&error))?;
        let status = response.status().as_u16();
        refused("Upload", status, &response.text())?;

        // S3 can answer 200 and still report a failure in the body...
        if response.text().contains("<Error>") {
            return refused("Upload", 500, &response.text());
        }

        Ok(())
    }

    pub async fn delete(&self, key: &str) -> Result<(), S3Error> {
        let url = self
            .location
            .delete_object(Some(&self.credentials), key)
            .sign(SIGNATURE_LIFETIME);
        let response = client::delete(url.as_str())
            .await
            .map_err(|error| unreachable(&error))?;

        refused("Delete", response.status().as_u16(), &response.text())
    }
}

fn unreachable(error: &client::Error) -> S3Error {
    S3Error::Unreachable(without_address(&error.to_string()))
}

/// The client names the signed address before the cause. The page has the address already, and the
/// signature is nobody's business.
pub fn without_address(error: &str) -> String {
    let split = error
        .split_once("error sending request for url (")
        .and_then(|(start, rest)| Some((start, rest.split_once("): ")?.1)));

    operations::one_line(&match split {
        Some((start, cause)) => format!("{start}{cause}"),
        None => error.to_owned(),
    })
}

/// Why a storage has no copy, in the few words that fit beside its name. The backup's own row has
/// all of it.
pub fn in_short(error: &str) -> String {
    let error = without_address(error);
    let error = error.trim_end_matches('.');
    if !error.starts_with(UNREACHABLE) {
        return error.to_owned();
    }

    let cause = error.to_ascii_lowercase();
    let is = |words: &[&str]| words.iter().any(|word| cause.contains(word));
    if is(&["dns error", "failed to lookup", "name or service not known"]) {
        "its address does not resolve".into()
    } else if is(&["connection refused"]) {
        "it refuses connections".into()
    } else if is(&["timed out", "timeout"]) {
        "it did not answer in time".into()
    } else if is(&["certificate"]) {
        "its certificate was not accepted".into()
    } else {
        error.to_owned()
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
    fn a_reason_leaves_the_signed_address_out() {
        let sending =
            "could not reach the endpoint: error sending request for url (http://s3.lan/a?X-Amz-Signature=1f)";
        assert_eq!(
            without_address(&format!("{sending}: connection refused")),
            "could not reach the endpoint: connection refused"
        );
        assert!(!without_address(sending).contains("Signature"));
        assert_eq!(without_address("Upload was refused"), "Upload was refused");

        for (cause, short) in [
            (
                "client error (Connect): dns error: failed to lookup address information",
                "its address does not resolve",
            ),
            (
                "client error (Connect): tcp connect error: Connection refused (os error 111)",
                "it refuses connections",
            ),
            ("operation timed out", "it did not answer in time"),
            ("broken pipe", "could not reach the endpoint: broken pipe"),
        ] {
            assert_eq!(in_short(&format!("{sending}: {cause}")), short);
        }
        assert_eq!(
            in_short("Upload was refused with HTTP 403: AccessDenied"),
            "Upload was refused with HTTP 403: AccessDenied"
        );
    }

    #[test]
    fn path_style_keeps_the_bucket_in_the_path() {
        let bucket = Bucket::new("http://10.0.0.5:3900", true, "backups", "garage", "GK1", "secret").unwrap();
        let url = bucket.location.put_object(None, "x").sign(SIGNATURE_LIFETIME);

        assert_eq!(url.host_str(), Some("10.0.0.5"));
        assert!(url.path().starts_with("/backups/x"));
    }
}
