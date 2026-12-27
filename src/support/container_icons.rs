//! Icons of containers that are files: `repo:…` in the service's repository, `container:…` in the
//! container. The hub reads them after a deploy and after a save that changed one, and keeps the
//! last it could read, so no page ever waits for a machine.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hub_ops::{is_valid_name, labels};
use laravel::str::Uuid;
use laravel::task;
use sha2::{Digest, Sha256};

use crate::config::hub::Hub;
use crate::models::Service;
use crate::support::git::Reader;
use crate::support::{deploys, displays, icons, machines};

const LARGEST: usize = 256 * 1024;

/// A Compose service and the file its icon is.
pub type IconFile = (String, String);

/// Whether an icon is a file the hub has to fetch.
pub fn is_file(icon: &str) -> bool {
    icon.starts_with("repo:") || icon.starts_with("container:")
}

/// Reads the icon files a service's saved Compose file names. One that can't be read leaves the
/// icon the hub has. Says what could not be read, for the deploy's log.
pub async fn refresh(hub: &Hub, service: &Service) -> laravel::Result<Option<String>> {
    let wanted = wanted(service).await?;
    let folder = folder(hub, service.uuid);
    forget_others(&folder, &wanted).await;

    let mut report = String::new();
    for (name, icon) in &wanted {
        let read = match icons::check(icon, true) {
            Err(shape) => Err(shape.to_owned()),
            Ok(()) => read(hub, service, name, icon).await,
        };
        let read = match read {
            Ok(bytes) if image_type(&bytes).is_none() => Err("it is no PNG, JPEG, GIF, WebP or ICO image".to_owned()),
            read => read,
        };
        let stored = match read {
            // A save in the meantime reads its own.
            Ok(_) if !is_still_wanted(service, name, icon).await? => continue,
            Ok(bytes) => store(&folder, name, &bytes).await.map_err(|error| error.to_string()),
            Err(reason) => Err(reason),
        };
        if let Err(reason) = stored {
            report.push_str(&format!("! The icon {icon} of {name} could not be read: {reason}\n"));
        }
    }

    Ok((!report.is_empty()).then(|| report.trim_end().to_owned()))
}

/// After a save: reads the icon files in the background when the labels ask for others than before.
pub async fn refresh_changed(hub: &Hub, before: &[IconFile], service: &Service) -> laravel::Result<()> {
    if before == wanted(service).await? {
        return Ok(());
    }
    let (hub, service) = (hub.clone(), service.clone());

    task::background(async move {
        if let Some(report) = refresh(&hub, &service).await? {
            tracing::info!(service = %service.name, "{report}");
        }
        Ok(())
    })?;

    Ok(())
}

/// The address a page draws a stored icon from. It changes with the picture, so a browser may keep it.
pub async fn address(hub: &Hub, service: Uuid, name: &str) -> Option<String> {
    let bytes = stored(hub, service, name).await?;
    let version = &hex::encode(Sha256::digest(&bytes))[..8];

    Some(format!("/container-icons/{service}/{name}?v={version}"))
}

/// A stored icon. The name comes from an address, so it may be anything.
pub async fn stored(hub: &Hub, service: Uuid, name: &str) -> Option<Vec<u8>> {
    if !is_valid_name(name) {
        return None;
    }

    tokio::fs::read(folder(hub, service).join(name)).await.ok()
}

/// Drops the icons of a service that is gone.
pub async fn forget(hub: &Hub, service: Uuid) {
    let _ = tokio::fs::remove_dir_all(folder(hub, service)).await;
}

/// The type of a picture, told by its first bytes. Bitmaps only: a browser gets it from the hub's
/// own address, so nothing that can carry a script (SVG, HTML) gets through.
pub fn image_type(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', ..] => Some("image/gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        [0, 0, 1, 0, ..] => Some("image/x-icon"),
        _ => None,
    }
}

fn folder(hub: &Hub, service: Uuid) -> PathBuf {
    hub.data_dir().join("container-icons").join(service.to_string())
}

/// Every Compose service whose icon is a file, also one written in a way no file can be read by.
pub async fn wanted(service: &Service) -> laravel::Result<Vec<IconFile>> {
    let env = match labels::displays_vary(&service.compose) {
        true => displays::variables(service).await?,
        false => BTreeMap::new(),
    };

    Ok(labels::displays_in(&service.compose, &env)
        .into_iter()
        .filter_map(|(name, display)| Some((name, display.icon?)))
        .filter(|(name, icon)| is_valid_name(name) && is_file(icon))
        .collect())
}

async fn is_still_wanted(service: &Service, name: &str, icon: &str) -> laravel::Result<bool> {
    let Some(service) = Service::find(service.id).await? else {
        return Ok(false);
    };

    Ok(wanted(&service)
        .await?
        .iter()
        .any(|(of, file)| of == name && file == icon))
}

async fn read(hub: &Hub, service: &Service, name: &str, icon: &str) -> Result<Vec<u8>, String> {
    if let Some(path) = icon.strip_prefix("repo:") {
        return read_from_repository(hub, service, path).await;
    }
    let path = icon.strip_prefix("container:").unwrap_or(icon);
    let engine = deploys::containers(service, hub)
        .await
        .map_err(|error| error.to_string())?;

    machines::answer(engine.copy_out(&format!("{}-{name}", service.app_name), path, LARGEST)).await
}

/// As the repository was at the commit the saved Compose file is from. The reader itself takes no
/// more than `LARGEST`.
async fn read_from_repository(hub: &Hub, service: &Service, path: &str) -> Result<Vec<u8>, String> {
    let (Some(source), Some(commit)) = (service.source(), service.commit.as_deref()) else {
        return Err("the service doesn't deploy from a Git repository".into());
    };
    let read = async {
        let reader = Reader::of(hub, service).await?;
        reader.file(&source, commit, path).await
    };

    match read.await {
        Ok(Some(bytes)) => Ok(bytes),
        Ok(None) => Err(format!(
            "the repository has no {path} at {}",
            &commit[..commit.len().min(7)]
        )),
        Err(error) => Err(error.to_string()),
    }
}

/// Written beside the old one and renamed, so nobody ever gets half a picture.
async fn store(folder: &Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    // No Compose service starts with a dot, so this is never served.
    let partial = folder.join(format!(".{}", hub_ops::hex(8)));
    tokio::fs::create_dir_all(folder).await?;
    tokio::fs::write(&partial, bytes).await?;

    tokio::fs::rename(&partial, folder.join(name)).await
}

/// Removes what no label asks for any more.
async fn forget_others(folder: &Path, wanted: &[IconFile]) {
    let Ok(mut files) = tokio::fs::read_dir(folder).await else {
        return;
    };
    while let Ok(Some(file)) = files.next_entry().await {
        let name = file.file_name();
        if is_valid_name(&name.to_string_lossy()) && !wanted.iter().any(|(of, _)| name == of.as_str()) {
            let _ = tokio::fs::remove_file(file.path()).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::image_type;

    #[test]
    fn only_bitmaps_are_pictures() {
        assert_eq!(image_type(b"\x89PNG\r\n\x1a\nrest"), Some("image/png"));
        assert_eq!(image_type(b"RIFF\x10\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(image_type(b"\0\0\x01\0\x01\0"), Some("image/x-icon"));
        for refused in [
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>".as_slice(),
            b"<?xml version=\"1.0\"?><svg/>",
            b"RIFF\x10\0\0\0WAVEfmt ",
            b"<!doctype html>",
            b"",
        ] {
            assert_eq!(image_type(refused), None);
        }
    }
}
