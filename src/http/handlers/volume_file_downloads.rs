use std::io;
use std::time::Duration;

use axum::http::header::{CONTENT_LENGTH, HeaderValue, X_CONTENT_TYPE_OPTIONS};
use hub_ops::volume_files;
use laravel::config::Section;
use laravel::http::Download;
use laravel::prelude::*;
use laravel::stream::try_stream;
use laravel::{inertia, task};
use tokio::sync::mpsc;

use crate::config::hub::Hub;
use crate::http::handlers::volume_files::{Place, base};
use crate::support::volume_helpers::{Labels, ask_claims, open, words, work_on};

/// Chunks on their way to a browser that reads slower than the machine sends.
const AHEAD: usize = 8;

const LOOK: Duration = Duration::from_secs(2);

enum Part {
    Bytes(Vec<u8>),
    /// All of it was sent. Without this the download breaks off, so the browser never takes a part
    /// for the whole.
    End,
    Failed(String),
}

/// Sends a file as it is, a folder as a tar, straight from the volume.
pub async fn show(
    hub: Section<Hub>,
    Params((server, volume)): Params<(String, String)>,
    Query(place): Query<Place>,
) -> laravel::Result<Response> {
    let refused = |name: &str, reason: String| {
        inertia::flash("error", format!("{name} was not downloaded. {reason}"))?;
        Ok(Redirect::back().into_response())
    };
    let path = place.path.unwrap_or_default();
    let (machine, volume) = match open(&hub, &server, &volume).await? {
        Ok(opened) => opened,
        Err(reason) => return refused(base(&path), reason),
    };
    let name = if path.is_empty() { &volume.name } else { base(&path) };
    let (download, claims) = task::join!(
        machine.engine.download_file(&volume.name, &path),
        ask_claims(&machine, &volume)
    );
    let download = match download {
        Ok(download) => download,
        Err(error) => return refused(name, words(&error, &machine, &volume).await?),
    };
    let size = download.size();
    let name = if download.is_folder() {
        format!("{name}.tar")
    } else {
        name.to_owned()
    };

    let claims = claims.unwrap_or_else(|_| vec![volume.labels.clone()]);
    let before = work_on(&claims).await?;
    let (sender, mut parts) = mpsc::channel(AHEAD);
    // Apart from the response, which is dropped as soon as the browser goes away: the helper has
    // to be let go then.
    task::spawn(async move {
        let mut download = download;
        task::select! {
            () = send(&mut download, &sender) => {}
            () = make_way(&claims, before, &sender) => {}
            () = sender.closed() => {}
        }
        download.end().await;
    });
    let chunks = try_stream! {
        loop {
            match parts.recv().await {
                Some(Part::Bytes(bytes)) => yield bytes,
                Some(Part::End) => break,
                Some(Part::Failed(reason)) => Err(io::Error::other(reason))?,
                None => Err(io::Error::other("a download from a volume was cut off"))?,
            }
        }
    };
    let chunks: laravel::stream::BoxStream<'static, io::Result<Vec<u8>>> = Box::pin(chunks);

    let mut response = Download::try_stream(name, chunks).into_response();
    let headers = response.headers_mut();
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    if let Some(size) = size {
        headers.insert(CONTENT_LENGTH, HeaderValue::from(size));
    }

    Ok(response)
}

/// Fails only when nobody reads any more.
async fn send(download: &mut volume_files::Download, sender: &mpsc::Sender<Part>) {
    loop {
        let part = match download.read().await {
            Ok(Some(bytes)) => Part::Bytes(bytes),
            Ok(None) => Part::End,
            Err(error) => Part::Failed(error.to_string()),
        };
        let is_last = !matches!(part, Part::Bytes(_));
        if sender.send(part).await.is_err() || is_last {
            return;
        }
    }
}

/// Waits until the hub needs the volume for itself. It ends the helpers then, but the engines can't
/// end one whose reader has stopped reading. A download that began during the work may go on for as
/// long as it moves.
async fn make_way(claims: &[Labels], before: Option<String>, sender: &mpsc::Sender<Part>) {
    let mut stuck = 0;
    loop {
        task::sleep(LOOK).await;
        let Ok(work @ Some(_)) = work_on(claims).await else {
            continue;
        };
        stuck = if sender.capacity() == 0 { stuck + 1 } else { 0 };
        if work != before || stuck > 1 {
            return;
        }
    }
}
