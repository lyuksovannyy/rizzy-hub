//! Backups on their way out of the storage: straight from the bucket to the browser, with nothing
//! kept on the hub's disk.
//!
//! A service's backup goes out as one plain tar: `manifest.json` first, so whoever reads it back
//! knows what it is before the rest is there, then its volumes and dumps as they lie in the storage.

use std::io;

use axum::http::header::{CONTENT_LENGTH, HeaderValue, X_CONTENT_TYPE_OPTIONS};
use hub_ops::archive::{TAR_END, tar_header, tar_padding};
use laravel::http::Download;
use laravel::prelude::*;
use laravel::stream::{BoxStream, try_stream};
use laravel::task;
use laravel::time::Timestamp;
use laravel::time::tz::TimeZone;
use tokio::sync::mpsc;

use crate::models::{Backup, S3Destination};
use crate::support::backup_identity::Identity;
use crate::support::backups::copies_in_order;
use crate::support::s3::{Bucket, S3Error};

/// The first file of a downloaded backup.
pub const MANIFEST: &str = "manifest.json";

/// Chunks on their way to a browser that reads slower than the storage sends.
const AHEAD: usize = 8;

/// What is sent, in order.
enum Piece {
    Bytes(Vec<u8>),
    Object { key: String, size: u64 },
}

/// A file that is ready to be sent.
pub struct Outgoing {
    name: String,
    bucket: Bucket,
    pieces: Vec<Piece>,
}

/// One object of the storage and how large it must be, where that is known.
struct Wanted {
    key: String,
    size: Option<u64>,
}

/// A service's backup as one tar. The inner error says why no storage can give it.
pub async fn whole(backup: &Backup, app_name: &str, tz: &TimeZone) -> laravel::Result<Result<Outgoing, String>> {
    let (volumes, dumps) = (backup.volume_names(), backup.dump_names());
    let recorded = backup.identity.as_ref().map(|identity| &identity.0);
    // The row and the manifest list the same files in the same order.
    let sizes = |at: usize| {
        let recorded = recorded?;
        match at.checked_sub(volumes.len()) {
            None => recorded.volumes.get(at).map(|volume| volume.size),
            Some(at) => recorded.databases.get(at).map(|dump| dump.size),
        }
    };
    let wanted: Vec<Wanted> = volumes
        .iter()
        .map(|volume| backup.key(volume))
        .chain(dumps.iter().map(|file| backup.dump_key(file)))
        .enumerate()
        .map(|(at, key)| Wanted { key, size: sizes(at) })
        .collect();
    let (bucket, sizes) = match held(copies(backup).await?, &wanted).await {
        Ok(held) => held,
        Err(error) => return Ok(Err(error)),
    };

    let (volume_sizes, dump_sizes) = sizes.split_at(volumes.len());
    let identity = Identity::of_row(backup, volume_sizes, dump_sizes).await?;
    let manifest = serde_json::to_vec_pretty(&identity)?;
    let modified = u64::try_from(backup.created_at.as_second()).unwrap_or_default();
    let files = identity
        .volumes
        .iter()
        .map(|volume| &volume.file)
        .chain(identity.databases.iter().map(|dump| &dump.file));

    let mut head = tar_header(MANIFEST, manifest.len() as u64, modified);
    head.extend(&manifest);
    head.resize(head.len() + tar_padding(manifest.len() as u64), 0);
    let mut pieces = Vec::new();
    for ((file, wanted), size) in files.zip(wanted).zip(sizes) {
        head.extend(tar_header(file, size, modified));
        pieces.push(Piece::Bytes(std::mem::take(&mut head)));
        pieces.push(Piece::Object { key: wanted.key, size });
        head.resize(tar_padding(size), 0);
    }
    head.extend(TAR_END);
    pieces.push(Piece::Bytes(head));

    Ok(Ok(Outgoing {
        name: format!("{}.tar", stamped(slug(app_name), backup.created_at, tz)),
        bucket,
        pieces,
    }))
}

/// One dump out of a service's backup.
pub async fn dump(backup: &Backup, file: &str, tz: &TimeZone) -> laravel::Result<Result<Outgoing, String>> {
    let wanted = Wanted {
        key: backup.dump_key(file),
        size: None,
    };
    let (name, extension) = file.split_once('.').unwrap_or((file, "dump"));
    let name = format!("{}.{extension}", stamped(name, backup.created_at, tz));

    Ok(one(copies(backup).await?, wanted, name).await)
}

/// A backup kept as one object under `key`, on the destinations named in `stored_on`.
pub async fn single(key: &str, stored_on: Option<&str>, size: i64) -> laravel::Result<Result<Outgoing, String>> {
    let names: Vec<&str> = stored_on.unwrap_or_default().lines().collect();
    let destinations = S3Destination::by_priority()
        .await?
        .into_iter()
        .filter(|destination| names.contains(&destination.name.as_str()))
        .collect();
    let wanted = Wanted {
        key: key.to_owned(),
        size: u64::try_from(size).ok().filter(|size| *size > 0),
    };
    let name = key.rsplit('/').next().unwrap_or(key).to_owned();

    Ok(one(destinations, wanted, name).await)
}

async fn one(destinations: Vec<S3Destination>, wanted: Wanted, name: String) -> Result<Outgoing, String> {
    let wanted = [wanted];
    let (bucket, sizes) = held(destinations, &wanted).await?;
    let [Wanted { key, .. }] = wanted;

    Ok(Outgoing {
        name,
        bucket,
        pieces: vec![Piece::Object { key, size: sizes[0] }],
    })
}

/// The destinations that took the backup, by priority.
async fn copies(backup: &Backup) -> laravel::Result<Vec<S3Destination>> {
    Ok(copies_in_order(backup.id)
        .await?
        .into_iter()
        .filter(|(copy, _)| copy.status == "succeeded")
        .map(|(_, destination)| destination)
        .collect())
}

/// The first destination that has all of it, with the sizes. Asked before anything is sent, so a
/// file that is gone is said on the page and not by a download that breaks off.
async fn held(destinations: Vec<S3Destination>, wanted: &[Wanted]) -> Result<(Bucket, Vec<u64>), String> {
    if destinations.is_empty() {
        return Err("No S3 destination has a copy of it any more.".into());
    }

    let mut refusals = Vec::new();
    for destination in destinations {
        let found = async {
            let bucket = destination.client().map_err(|e| e.to_string())?;
            let mut sizes = Vec::new();
            for Wanted { key, size } in wanted {
                let found = bucket.size(key).await.map_err(|e| e.to_string())?;
                if let Some(size) = size.filter(|size| *size != found) {
                    return Err(format!("{key} has {found} bytes there, not {size}"));
                }
                sizes.push(found);
            }
            Ok((bucket, sizes))
        }
        .await;
        match found {
            Ok(found) => return Ok(found),
            Err(error) => refusals.push(format!("{}: {error}", destination.name)),
        }
    }

    Err(refusals.join("; "))
}

/// `wiki-20261228-0300`, in the hub's time zone.
fn stamped(name: &str, at: Timestamp, tz: &TimeZone) -> String {
    format!("{name}-{}", at.to_zoned_datetime(tz.clone()).format("%Y%m%d-%H%M"))
}

/// `wiki` of `wiki-ab12cd`.
fn slug(app_name: &str) -> &str {
    app_name.rsplit_once('-').map_or(app_name, |(slug, _)| slug)
}

impl Outgoing {
    fn size(&self) -> u64 {
        self.pieces
            .iter()
            .map(|piece| match piece {
                Piece::Bytes(bytes) => bytes.len() as u64,
                Piece::Object { size, .. } => *size,
            })
            .sum()
    }

    pub fn into_response(self) -> Response {
        let (size, name) = (self.size(), self.name.clone());
        let (sender, mut parts) = mpsc::channel(AHEAD);
        // In a task of the app's: the body is read when the request is long over.
        task::spawn(async move {
            let last = self.send(&sender).await;
            let _ = sender.send(last.map(|()| None)).await;
        });
        let chunks = try_stream! {
            loop {
                match parts.recv().await {
                    Some(Ok(Some(bytes))) => yield bytes,
                    Some(Ok(None)) => break,
                    Some(Err(error)) => Err(io::Error::other(error))?,
                    None => Err(io::Error::other("a download of a backup was cut off"))?,
                }
            }
        };
        let chunks: BoxStream<'static, io::Result<Vec<u8>>> = Box::pin(chunks);
        let mut response = Download::try_stream(name, chunks).into_response();
        let headers = response.headers_mut();
        headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
        headers.insert(CONTENT_LENGTH, HeaderValue::from(size));

        response
    }

    /// Ends early, and well, when nobody reads any more. An error breaks the download off, so the
    /// browser never takes a part for the whole.
    async fn send(self, sender: &mpsc::Sender<Result<Option<Vec<u8>>, S3Error>>) -> Result<(), S3Error> {
        for piece in self.pieces {
            let (key, size) = match piece {
                Piece::Bytes(bytes) => {
                    if sender.send(Ok(Some(bytes))).await.is_err() {
                        return Ok(());
                    }
                    continue;
                }
                Piece::Object { key, size } => (key, size),
            };
            let mut object = self.bucket.stream(&key).await?;
            let mut left = size;
            while let Some(chunk) = object.read().await? {
                left = left
                    .checked_sub(chunk.len() as u64)
                    .ok_or(S3Error::Unexpected("a download that grew"))?;
                if sender.send(Ok(Some(chunk))).await.is_err() {
                    return Ok(());
                }
            }
            if left > 0 {
                return Err(S3Error::Unexpected("a download that was cut short"));
            }
        }

        Ok(())
    }
}
