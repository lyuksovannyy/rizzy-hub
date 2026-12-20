//! The search engines' own icons for the startpage's search menu. Each is fetched from the
//! engine's site and kept on disk for 30 days, so the hub ships none of them.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use laravel::http::client::{self, reqwest::redirect::Policy};
use laravel::stream::TryStreamExt;

use crate::config::hub::Hub;

const KEEP: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// How long a failed fetch stands before the next visitor tries again.
const RETRY: Duration = Duration::from_secs(60 * 60);
const TIMEOUT: Duration = Duration::from_secs(10);
const LARGEST: usize = 256 * 1024;

/// Where each engine's icon lives. A fixed list: the hub never fetches an address a person typed.
const SOURCES: &[(&str, &str)] = &[
    ("google", "https://www.google.com/favicon.ico"),
    ("duckduckgo", "https://duckduckgo.com/favicon.ico"),
    ("bing", "https://www.bing.com/favicon.ico"),
    ("brave", "https://brave.com/static-assets/images/brave-favicon.png"),
    (
        "startpage",
        "https://cdn.startpage.com/sp/cdn/favicons/favicon-32x32-gradient.png",
    ),
];

#[derive(Clone)]
pub struct Icon {
    pub path: PathBuf,
    pub content_type: &'static str,
}

/// The engine's icon, fetched when there is none younger than 30 days. An icon past that age
/// still serves when the engine can't be reached. `None` for an unknown engine or no icon.
pub async fn find(hub: &Hub, engine: &str) -> Option<Icon> {
    let (name, url) = SOURCES.iter().find(|(name, _)| *name == engine)?;
    let dir = hub.data_dir().join("engine-icons");
    let stored = stored(&dir, name).await;
    if let Some((icon, age)) = &stored
        && *age < KEEP
    {
        return Some(icon.clone());
    }

    let missed = dir.join(format!("{name}.missed"));
    if age_of(&missed).await.is_none_or(|age| age >= RETRY) {
        match fetch(url).await {
            Some((bytes, kind)) => {
                let path = dir.join(format!("{name}.{}", kind.extension));
                // Written beside it and renamed, so a request never reads half an icon.
                static WRITES: AtomicU64 = AtomicU64::new(0);
                let partial = dir.join(format!(
                    "{name}.{}-{}.partial",
                    std::process::id(),
                    WRITES.fetch_add(1, Ordering::Relaxed)
                ));
                if tokio::fs::create_dir_all(&dir).await.is_ok()
                    && tokio::fs::write(&partial, &bytes).await.is_ok()
                    && tokio::fs::rename(&partial, &path).await.is_ok()
                {
                    let _ = tokio::fs::remove_file(&missed).await;
                    // An icon that came back in another format replaces the old file, which
                    // would otherwise be found first and count as stale for ever.
                    for other in KINDS.iter().filter(|other| other.extension != kind.extension) {
                        let _ = tokio::fs::remove_file(dir.join(format!("{name}.{}", other.extension))).await;
                    }
                    return Some(Icon {
                        path,
                        content_type: kind.content_type,
                    });
                }
                let _ = tokio::fs::remove_file(&partial).await;
            }
            None => {
                let _ = tokio::fs::create_dir_all(&dir).await;
                let _ = tokio::fs::write(&missed, b"").await;
            }
        }
    }

    stored.map(|(icon, _)| icon)
}

async fn stored(dir: &Path, name: &str) -> Option<(Icon, Duration)> {
    for kind in KINDS {
        let path = dir.join(format!("{name}.{}", kind.extension));
        if let Some(age) = age_of(&path).await {
            return Some((
                Icon {
                    path,
                    content_type: kind.content_type,
                },
                age,
            ));
        }
    }

    None
}

async fn age_of(path: &Path) -> Option<Duration> {
    let modified = tokio::fs::metadata(path).await.ok()?.modified().ok()?;

    Some(SystemTime::now().duration_since(modified).unwrap_or_default())
}

/// Redirects aren't followed, so the hub asks the listed address and nothing else, and the
/// answer is read only up to the size limit.
async fn fetch(url: &str) -> Option<(Vec<u8>, &'static Kind)> {
    let response = client::get(url)
        .timeout(TIMEOUT)
        .configure_transport(|transport| transport.redirect(Policy::none()))
        .stream()
        .await
        .ok()?;
    if !response.successful() {
        return None;
    }

    let mut bytes = Vec::new();
    let mut chunks = response.chunks();
    while let Some(chunk) = chunks.try_next().await.ok()? {
        if bytes.len() + chunk.len() > LARGEST {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    let kind = KINDS.iter().find(|kind| bytes.starts_with(kind.magic))?;

    Some((bytes, kind))
}

struct Kind {
    extension: &'static str,
    content_type: &'static str,
    magic: &'static [u8],
}

/// Bitmap formats only, told by their first bytes: whatever the site answers is served to
/// the browser as an image, so nothing that can carry a script (SVG, HTML) gets through.
const KINDS: &[Kind] = &[
    Kind {
        extension: "ico",
        content_type: "image/x-icon",
        magic: &[0, 0, 1, 0],
    },
    Kind {
        extension: "png",
        content_type: "image/png",
        magic: b"\x89PNG\r\n\x1a\n",
    },
    Kind {
        extension: "gif",
        content_type: "image/gif",
        magic: b"GIF8",
    },
    Kind {
        extension: "jpg",
        content_type: "image/jpeg",
        magic: &[0xff, 0xd8, 0xff],
    },
];
