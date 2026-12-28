//! What operations that were cut off left in the hub's data directory. Only names the hub gives
//! are touched; anything else in there is somebody's.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use laravel::str::Uuid;
use laravel::task;
use laravel::time::{Timestamp, ToSpan};

use super::SETTLED_HOURS;
use crate::config::hub::Hub;
use crate::models::{Backup, DatabaseBackup, Deployment, HubBackup};

/// Whose files they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Work {
    Deployment(u64),
    Backup(u64),
    DatabaseBackup(u64),
    HubBackup(u64),
    /// The file of an uploaded backup, on its way to the storages or kept to try again.
    Upload(Uuid),
    /// No row says whether it still runs: its age alone does.
    Unnamed,
}

impl Work {
    async fn is_unfinished(self) -> laravel::Result<bool> {
        const ACTIVE: [&str; 2] = ["queued", "running"];

        match self {
            Self::Deployment(id) => {
                Deployment::query()
                    .filter(Deployment::id.eq(id))
                    .filter(Deployment::is_unfinished())
                    .exists()
                    .await
            }
            Self::Backup(id) => {
                Backup::query()
                    .filter(Backup::id.eq(id))
                    .filter(Backup::status.is_in(ACTIVE))
                    .exists()
                    .await
            }
            Self::DatabaseBackup(id) => {
                DatabaseBackup::query()
                    .filter(DatabaseBackup::id.eq(id))
                    .filter(DatabaseBackup::status.is_in(ACTIVE))
                    .exists()
                    .await
            }
            Self::HubBackup(id) => {
                HubBackup::query()
                    .filter(HubBackup::id.eq(id))
                    .filter(HubBackup::status.is_in(ACTIVE))
                    .exists()
                    .await
            }
            Self::Upload(uuid) => {
                Backup::query()
                    .filter(Backup::uuid.eq(uuid))
                    .filter(Backup::status.is_in(ACTIVE))
                    .exists()
                    .await
            }
            Self::Unnamed => Ok(false),
        }
    }
}

fn is_hex(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// `builds`: a deploy's copy of the repository, and a fetch without an account.
fn build(name: &str) -> Option<Work> {
    if let Some(random) = name.strip_prefix("git-")
        && is_hex(random)
    {
        return Some(Work::Unnamed);
    }

    name.rsplit_once('-')?.1.parse().ok().map(Work::Deployment)
}

fn restore(name: &str) -> Option<Work> {
    if let Some(rest) = name.strip_prefix("database-") {
        return rest.split_once('-')?.0.parse::<u64>().is_ok().then_some(Work::Unnamed);
    }

    match name {
        "hub" => Some(Work::Unnamed),
        _ => name.parse().ok().map(Work::Deployment),
    }
}

fn backup(name: &str) -> Option<Work> {
    if let Some(id) = name.strip_prefix("database-") {
        return id.parse().ok().map(Work::DatabaseBackup);
    }
    if let Some(id) = name.strip_prefix("hub-") {
        return id.parse().ok().map(Work::HubBackup);
    }
    if let Some(uuid) = name.strip_prefix("upload-") {
        return Uuid::parse_str(uuid).ok().map(Work::Upload);
    }

    name.parse().ok().map(Work::Backup)
}

/// `dumps`: a dump on its way to a browser, which the download deletes when it is through. As in
/// `AbCd1234-wiki-20261228-010203.sql`.
fn dump(name: &str) -> Option<Work> {
    let (random, rest) = name.split_once('-')?;
    let (stem, _) = rest.split_once('.')?;
    let mut parts = stem.rsplitn(3, '-');
    let (time, day, database) = (parts.next()?, parts.next()?, parts.next()?);
    let is_number = |text: &str, digits: usize| text.len() == digits && text.bytes().all(|b| b.is_ascii_digit());
    let is_ours = random.len() == 8
        && random.bytes().all(|b| b.is_ascii_alphanumeric())
        && !database.is_empty()
        && is_number(day, 8)
        && is_number(time, 6);

    is_ours.then_some(Work::Unnamed)
}

/// Whose a file or folder of this name is; `None` for a name the hub doesn't give.
type Reader = fn(&str) -> Option<Work>;

/// Removes them and answers how many there were.
pub(super) async fn remove_old(hub: &Hub) -> laravel::Result<usize> {
    let data = hub.data_dir();
    let mut removed = 0;
    let kinds: [(&str, Reader); 4] = [
        ("builds", build),
        ("restores", restore),
        ("backups", backup),
        ("dumps", dump),
    ];
    for (folder, work_of) in kinds {
        for (name, path) in listed(&data.join(folder)).await {
            let Some(work) = work_of(&name) else { continue };
            if work.is_unfinished().await? || !are_settled(vec![path.clone()]).await? {
                continue;
            }
            removed += usize::from(remove(&path).await);
        }
    }

    // An upload is up to three files, and any part that arrives makes all of them young.
    let mut uploads: BTreeMap<Uuid, Vec<PathBuf>> = BTreeMap::new();
    for (name, path) in listed(&data.join("uploads")).await {
        if let Some((uuid, "part" | "json" | "new")) = name.split_once('.')
            && let Ok(uuid) = Uuid::parse_str(uuid)
        {
            uploads.entry(uuid).or_default().push(path);
        }
    }
    for files in uploads.into_values() {
        if !are_settled(files.clone()).await? {
            continue;
        }
        let mut is_gone = true;
        for file in &files {
            is_gone &= remove(file).await;
        }
        removed += usize::from(is_gone);
    }

    Ok(removed)
}

async fn listed(folder: &Path) -> Vec<(String, PathBuf)> {
    let mut found = Vec::new();
    let Ok(mut entries) = tokio::fs::read_dir(folder).await else {
        return found;
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        if let Ok(name) = entry.file_name().into_string() {
            found.push((name, entry.path()));
        }
    }

    found
}

/// Whether nothing in there changed for a day. What can't be read counts as young.
async fn are_settled(paths: Vec<PathBuf>) -> laravel::Result<bool> {
    let newest = task::spawn_blocking(move || {
        paths
            .iter()
            .map(|path| newest_change(path))
            .collect::<std::io::Result<Vec<_>>>()
    })
    .await?;
    let Some(newest) = newest.ok().and_then(|times| times.into_iter().max()) else {
        return Ok(false);
    };
    let settled = laravel::now().timestamp() - SETTLED_HOURS.hours();

    Ok(Timestamp::try_from(newest).is_ok_and(|newest| newest < settled))
}

fn newest_change(path: &Path) -> std::io::Result<SystemTime> {
    let about = path.symlink_metadata()?;
    let mut newest = about.modified()?;
    if about.is_dir() {
        for entry in std::fs::read_dir(path)? {
            newest = newest.max(newest_change(&entry?.path())?);
        }
    }

    Ok(newest)
}

/// Never follows a link: a link goes, and not what it leads to.
async fn remove(path: &Path) -> bool {
    let is_folder = tokio::fs::symlink_metadata(path)
        .await
        .is_ok_and(|about| about.is_dir());
    let outcome = match is_folder {
        true => tokio::fs::remove_dir_all(path).await,
        false => tokio::fs::remove_file(path).await,
    };
    if let Err(error) = &outcome {
        tracing::warn!(path = %path.display(), %error, "An old folder of the hub was not removed");
    }

    outcome.is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_names_the_hub_gives_are_its_own() {
        assert_eq!(build("wiki-ab12cd-17"), Some(Work::Deployment(17)));
        assert_eq!(build("git-0123456789abcdef"), Some(Work::Unnamed));
        assert_eq!(restore("17"), Some(Work::Deployment(17)));
        assert_eq!(restore("database-4-AbCdEfGh"), Some(Work::Unnamed));
        assert_eq!(backup("9"), Some(Work::Backup(9)));
        assert_eq!(backup("database-4"), Some(Work::DatabaseBackup(4)));
        assert_eq!(backup("hub-3"), Some(Work::HubBackup(3)));
        assert_eq!(dump("AbCd1234-wiki-20261228-010203.sql"), Some(Work::Unnamed));
        for name in ["mine", "notes.txt", "", "-", "upload-1", "database-x", "hub-"] {
            assert_eq!(backup(name), None, "{name}");
            assert_eq!(restore(name), None, "{name}");
            assert_eq!(dump(name), None, "{name}");
        }
        assert_eq!(build("git-mine"), None);
    }
}
