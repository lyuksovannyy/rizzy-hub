//! Files a service uses in place of its repository's. Each is a whole file, so it applies whatever
//! happens in the repository; `base_hash` tells when the file it was made from is another by now.

use laravel::model::{create, update};
use sha2::{Digest, Sha256};

use crate::models::{Service, ServiceFile};

/// The Compose file a deploy runs, given the one in the repository.
pub struct InForce {
    pub compose: String,
    pub overridden: bool,
    /// The repository's is no longer the one that was overridden.
    pub changed: bool,
}

pub async fn overrides(service: &Service) -> laravel::Result<Vec<ServiceFile>> {
    ServiceFile::query()
        .filter(ServiceFile::service_id.eq(service.id))
        .order_by(ServiceFile::path.asc())
        .get()
        .await
}

pub async fn in_force(service: &Service, path: &str, fetched: &str) -> laravel::Result<InForce> {
    Ok(match find(service, path).await? {
        Some(file) => InForce {
            changed: file.is_outdated(Some(fetched.as_bytes())),
            compose: String::clone(&file.content),
            overridden: true,
        },
        None => InForce {
            compose: fetched.to_owned(),
            overridden: false,
            changed: false,
        },
    })
}

/// Saves the Compose file of a service that deploys from Git: as an override, or as none when it
/// is the repository's own. Says whether it is overridden now.
pub async fn save_compose(service: &mut Service, text: &str) -> laravel::Result<bool> {
    let Some(source) = service.source() else {
        return Err(laravel::Error::msg("The service doesn't deploy from a Git repository."));
    };
    let fetched = service.repository_compose.clone();
    let overridden = save_file(service, &source.path, text, fetched.as_deref().map(str::as_bytes)).await?;
    let compose = match fetched {
        Some(fetched) if !overridden => fetched,
        _ => text.to_owned(),
    };
    update!(service { compose }).await?;

    Ok(overridden)
}

/// Back to the repository's Compose file.
pub async fn restore_compose(service: &mut Service) -> laravel::Result<()> {
    let Some(source) = service.source() else {
        return Ok(());
    };
    restore_file(service, &source.path).await?;
    if let Some(compose) = service.repository_compose.clone() {
        update!(service { compose }).await?;
    }

    Ok(())
}

/// Uses `text` in place of what the repository has at `path`, which is `original`. A text that is
/// the same overrides nothing, and an earlier override goes. Says whether there is one now.
pub async fn save_file(service: &Service, path: &str, text: &str, original: Option<&[u8]>) -> laravel::Result<bool> {
    if original.is_some_and(|original| same_lines(original, text.as_bytes())) {
        restore_file(service, path).await?;
        return Ok(false);
    }

    let base_hash = original.map(version);
    match find(service, path).await? {
        Some(mut file) => {
            update!(file {
                content: text,
                base_hash,
            })
            .await?;
        }
        None => {
            create!(ServiceFile {
                service_id: service.id,
                path,
                content: text,
                base_hash,
            })
            .await?;
        }
    }

    Ok(true)
}

pub async fn restore_file(service: &Service, path: &str) -> laravel::Result<()> {
    ServiceFile::query()
        .filter(ServiceFile::service_id.eq(service.id))
        .filter(ServiceFile::path.eq(path))
        .delete()
        .await?;

    Ok(())
}

pub fn version(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

async fn find(service: &Service, path: &str) -> laravel::Result<Option<ServiceFile>> {
    ServiceFile::query()
        .filter(ServiceFile::service_id.eq(service.id))
        .filter(ServiceFile::path.eq(path))
        .first()
        .await
}

/// A browser's text field turns every line ending into its own, and may leave out the last.
fn same_lines(a: &[u8], b: &[u8]) -> bool {
    let lines = |text: &[u8]| {
        String::from_utf8_lossy(text)
            .replace("\r\n", "\n")
            .trim_end()
            .to_owned()
    };

    a == b || lines(a) == lines(b)
}
