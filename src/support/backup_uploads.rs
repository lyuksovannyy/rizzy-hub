//! Backups somebody brings: the tar `backup_downloads` sends out, from this hub or another.
//!
//! It arrives in parts and is kept as `uploads/<uuid>.part` with a `.json` beside it, so an upload
//! goes on where it broke off. Its manifest is the first file in it, so what doesn't fit shows after
//! the first part. Nothing in it is trusted: no path is taken from the manifest, and every archive is
//! read to its end before a backup is recorded. Then the file moves to `backups/upload-<uuid>`, the
//! backup's UUID, until a storage has it.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use hub_ops::archive::{self, Member};
use hub_ops::is_valid_name;
use laravel::str::Uuid;
use laravel::stream::{self, StreamExt};
use laravel::task;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;

use crate::config::hub::Hub;
use crate::models::{Backup, S3Destination, Service};
use crate::support::backup_compare::{self, Comparison, Level};
use crate::support::backup_downloads::MANIFEST;
use crate::support::backup_identity::{FORMAT, Identity, volume_file};
use crate::support::backups::{self, Files, Local, human_size};
use crate::support::{operations, s3_checks};

/// How much of the file one request brings.
pub const PART_SIZE: usize = 8 * 1024 * 1024;

const LARGEST_MANIFEST: u64 = 1024 * 1024;

/// Left free on the hub's disk, which holds its database too.
const RESERVE: u64 = 512 * 1024 * 1024;

/// How long the rest of an upload keeps its room without a word from the browser. One that comes back
/// later finds what is free then.
const KEEPS_ROOM: Duration = Duration::from_secs(15 * 60);

const STORAGES_AT_ONCE: usize = 8;

const DISK_FULL: &str = "The hub's disk is full, so what had arrived was deleted. Make room on it and upload again.";

const FOREIGN: &str = "This file is not a backup that was downloaded from Rizzy Hub.";

/// One part or new upload at a time: two would both find the same place or the same room free.
static WRITING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The uploads this process is reading through.
static CHECKING: LazyLock<Mutex<HashSet<Uuid>>> = LazyLock::new(Mutex::default);

/// What is known of an upload beside its bytes.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Ticket {
    service: Uuid,
    size: u64,
    /// Why it was refused once all of it was there.
    refused: Option<String>,
    /// The backup it became.
    backup: Option<Uuid>,
}

pub struct Upload {
    pub uuid: Uuid,
    pub service: Service,
    folder: PathBuf,
    ticket: Ticket,
}

/// How far an upload has come.
#[derive(Debug, Serialize)]
pub struct Progress {
    pub received: u64,
    pub size: u64,
    /// `receiving`, `checking`, `refused`, `storing`, `stored`, or `unstored` when no storage took it.
    pub state: &'static str,
    pub error: Option<String>,
    /// The backup it became.
    pub backup: Option<Uuid>,
    /// How it differs from the service, once its manifest is there.
    pub comparison: Option<Comparison>,
}

/// Why a part was not taken.
#[derive(Debug)]
pub enum Refusal {
    /// It doesn't go on where the file ends, which is here.
    Offset(u64),
    /// This upload will never be a backup.
    Unusable(String),
}

/// Why an upload that has arrived is not taken as it is.
#[derive(Debug)]
pub enum Incomplete {
    Refused(String),
    /// It differs more from the service than was agreed to.
    Differs(Comparison),
}

/// Makes room for a file of `size` bytes. The inner error says why there is none.
pub async fn begin(hub: &Hub, service: &Service, size: u64) -> laravel::Result<Result<Upload, String>> {
    if !backups::has_destinations().await? {
        return Ok(Err(
            "Add an S3 destination first: that is where backups are kept.".into()
        ));
    }
    let folder = hub.data_dir().join("uploads");
    tokio::fs::create_dir_all(&folder).await?;
    let one = WRITING.lock().await;
    let room = archive::room_at(&folder)?
        .saturating_sub(RESERVE)
        .saturating_sub(awaited(&folder).await?);
    if room < size {
        return Ok(Err(format!(
            "The hub has {} left for uploads, and this backup needs {}.",
            human_size(room),
            human_size(size)
        )));
    }

    let upload = Upload {
        uuid: Uuid::new_v4(),
        service: service.clone(),
        folder,
        ticket: Ticket {
            service: service.uuid,
            size,
            refused: None,
            backup: None,
        },
    };
    upload.save().await?;
    tokio::fs::File::create(upload.part()).await?;
    drop(one);

    if let Err(error) = some_storage_answers().await? {
        upload.forget().await;
        return Ok(Err(error));
    }

    Ok(Ok(upload))
}

/// The bytes other uploads still bring.
async fn awaited(folder: &Path) -> laravel::Result<u64> {
    let mut awaited = 0;
    let mut files = tokio::fs::read_dir(folder).await?;
    while let Some(file) = files.next_entry().await? {
        let path = file.path();
        if path.extension().is_none_or(|extension| extension != "json") {
            continue;
        }
        // One that ends at this moment takes its files along.
        let Ok(ticket) = tokio::fs::read(&path).await else {
            continue;
        };
        let Ok(part) = tokio::fs::metadata(path.with_extension("part")).await else {
            continue;
        };
        let ticket: Ticket = serde_json::from_slice(&ticket)?;
        let is_silent = part
            .modified()
            .ok()
            .and_then(|written| SystemTime::now().duration_since(written).ok())
            .is_some_and(|silent| silent > KEEPS_ROOM);
        if !is_silent {
            awaited += ticket.size.saturating_sub(part.len());
        }
    }

    Ok(awaited)
}

/// Asked before gigabytes are sent for nothing: all at once, because somebody waits, until one takes
/// backups. The inner error says what each of them answered.
async fn some_storage_answers() -> laravel::Result<Result<(), String>> {
    let destinations = S3Destination::by_priority().await?;
    let asked = destinations.into_iter().map(async |destination| {
        let answer = s3_checks::check(&destination).await?;
        Ok::<_, laravel::Error>((destination.name, answer))
    });
    let mut answers = stream::iter(asked).buffer_unordered(STORAGES_AT_ONCE);
    let mut refusals = Vec::new();
    while let Some(answer) = answers.next().await {
        match answer? {
            (_, Some(Ok(()))) => return Ok(Ok(())),
            (name, Some(Err(refusal))) => refusals.push(format!("{name}: {}", refusal.why.trim_end_matches('.'))),
            (name, None) => refusals.push(format!("{name}: it was edited at this moment")),
        }
    }

    Ok(Err(format!(
        "No storage takes a backup now, so nothing was sent. {}.",
        refusals.join("; ")
    )))
}

/// Where the file of an uploaded backup lies until a storage has it.
fn kept_in(hub: &Hub, backup: Uuid) -> PathBuf {
    hub.data_dir().join("backups").join(format!("upload-{backup}"))
}

const KEPT: &str = "backup.tar";

/// Whether the hub still has the file of an uploaded backup.
pub fn is_kept(hub: &Hub, backup: Uuid) -> bool {
    kept_in(hub, backup).join(KEPT).exists()
}

pub async fn let_go(hub: &Hub, backup: Uuid) {
    let _ = tokio::fs::remove_dir_all(kept_in(hub, backup)).await;
}

/// Copies an uploaded backup that no storage took to the storages once more. The inner error says why
/// that can't be done.
pub async fn store_again(hub: &Hub, backup: Backup) -> laravel::Result<Result<(), String>> {
    let folder = kept_in(hub, backup.uuid);
    let path = folder.join(KEPT);
    let Some(identity) = backup.identity.clone().filter(|_| path.exists()) else {
        return Ok(Err("The hub no longer has the file. Upload it again.".into()));
    };
    let service = Service::find_or_fail(backup.service_id).await?;
    let tar = path.clone();
    let read = task::spawn_blocking(move || {
        // The cleanup takes what hasn't changed for a day.
        let _ = std::fs::File::options()
            .append(true)
            .open(&tar)
            .and_then(|file| file.set_modified(SystemTime::now()));
        let members = members_of(&tar, &identity.0)?;
        Ok::<_, String>((identity.0, members))
    })
    .await?;
    let (identity, members) = match read {
        Ok(read) => read,
        Err(error) => return Ok(Err(error)),
    };
    let Some(backup) = backups::claim_uploaded(&backup).await? else {
        return Ok(Err("It is on its way to the storage already, or it is there.".into()));
    };
    let files = files_of(&backup, &service.app_name, &identity, &members, &path);
    backups::store_uploaded(backup, files, folder)?;

    Ok(Ok(()))
}

/// The files in the tar at `path`, by the keys `backup` has for them.
fn files_of(
    backup: &Backup,
    app_name: &str,
    identity: &Identity,
    members: &BTreeMap<String, Member>,
    path: &Path,
) -> Files {
    let volumes = identity.volumes.iter().map(|volume| {
        let key = backup.key(&backups::volume_of(app_name, &volume.name));
        (volume.file.as_str(), key)
    });
    let dumps = identity.databases.iter().map(|dump| {
        let key = backup.dump_key(dump.file.trim_start_matches("dumps/"));
        (dump.file.as_str(), key)
    });

    std::iter::once((MANIFEST, backup.manifest_key()))
        .chain(volumes)
        .chain(dumps)
        .map(|(file, key)| {
            let Member { offset, size, .. } = members[file];
            let path = path.to_owned();
            (key, Local { path, offset, size })
        })
        .collect()
}

/// `uuid` was parsed as one, so it can be part of a path.
pub async fn find(hub: &Hub, uuid: Uuid) -> laravel::Result<Option<Upload>> {
    let folder = hub.data_dir().join("uploads");
    let Ok(ticket) = tokio::fs::read(folder.join(format!("{uuid}.json"))).await else {
        return Ok(None);
    };
    let ticket: Ticket = serde_json::from_slice(&ticket)?;
    let service = Service::query()
        .filter(Service::uuid.eq(ticket.service))
        .first()
        .await?;

    Ok(service.map(|service| Upload {
        uuid,
        service,
        folder,
        ticket,
    }))
}

impl Upload {
    fn part(&self) -> PathBuf {
        self.folder.join(format!("{}.part", self.uuid))
    }

    fn ticket_path(&self) -> PathBuf {
        self.folder.join(format!("{}.json", self.uuid))
    }

    async fn save(&self) -> laravel::Result<()> {
        // In one go, because the page may ask at this moment.
        let written = self.folder.join(format!("{}.new", self.uuid));
        tokio::fs::write(&written, serde_json::to_vec(&self.ticket)?).await?;
        tokio::fs::rename(&written, self.ticket_path()).await?;

        Ok(())
    }

    async fn received(&self) -> u64 {
        tokio::fs::metadata(self.part()).await.map_or(0, |part| part.len())
    }

    /// Adds the bytes that belong at `offset`.
    pub async fn add(&self, offset: u64, bytes: &[u8]) -> laravel::Result<Result<(), Refusal>> {
        let _one = WRITING.lock().await;
        let received = self.received().await;
        if offset != received || self.state() != "receiving" {
            return Ok(Err(Refusal::Offset(received)));
        }
        if received + bytes.len() as u64 > self.ticket.size {
            return Ok(Err(Refusal::Unusable(
                "More arrived than the file is large. It changed while it was sent.".into(),
            )));
        }

        if archive::room_at(&self.folder)? < RESERVE + bytes.len() as u64 {
            return Ok(Err(Refusal::Unusable(DISK_FULL.into())));
        }
        let mut part = tokio::fs::OpenOptions::new().append(true).open(self.part()).await?;
        let written = async {
            part.write_all(bytes).await?;
            part.flush().await
        }
        .await;
        if let Err(error) = written {
            use std::io::ErrorKind::{QuotaExceeded, StorageFull};
            if matches!(error.kind(), StorageFull | QuotaExceeded) {
                return Ok(Err(Refusal::Unusable(DISK_FULL.into())));
            }
            // Half a part would shift everything after it.
            part.set_len(received).await?;
            return Err(error.into());
        }

        Ok(Ok(()))
    }

    fn state(&self) -> &'static str {
        match (&self.ticket.refused, &self.ticket.backup) {
            (Some(_), _) => "refused",
            (None, Some(_)) => "stored",
            (None, None) if checking().contains(&self.uuid) => "checking",
            (None, None) => "receiving",
        }
    }

    /// The inner error says that this will never be a backup.
    pub async fn progress(&self) -> laravel::Result<Result<Progress, String>> {
        let (state, error) = match self.ticket.backup {
            Some(backup) => in_storage(backup).await?,
            None => (self.state(), self.ticket.refused.clone()),
        };
        let comparison = match state {
            "receiving" | "checking" => match self.identity().await {
                // A service without a readable file can be given one later.
                Ok(Some(identity)) => backup_compare::of(&identity, &self.service).await?.ok(),
                Ok(None) => None,
                Err(error) => return Ok(Err(error)),
            },
            _ => None,
        };

        Ok(Ok(Progress {
            received: match state {
                "receiving" | "checking" => self.received().await,
                _ => self.ticket.size,
            },
            size: self.ticket.size,
            state,
            error,
            backup: self.ticket.backup,
            comparison,
        }))
    }

    /// What it says it belongs to, once that has arrived.
    async fn identity(&self) -> Result<Option<Identity>, String> {
        let path = self.part();

        task::spawn_blocking(move || manifest(&path))
            .await
            .map_err(|e| e.to_string())?
    }

    /// Checks the whole file and stores it as a backup, both in the background: a large one takes
    /// minutes to read. The inner error says what is wrong with it from the outside. `accepts` is the
    /// worst difference from the service that was agreed to.
    pub async fn complete(mut self, hub: &Hub, accepts: Level) -> laravel::Result<Result<(), Incomplete>> {
        let refused = |error: &str| Ok(Err(Incomplete::Refused(error.to_owned())));
        match self.state() {
            "receiving" => {}
            "refused" => return refused(&self.ticket.refused.unwrap_or_default()),
            _ => return Ok(Ok(())),
        }
        if self.received().await != self.ticket.size {
            return refused("Not all of the file has arrived.");
        }
        if !backups::has_destinations().await? {
            return refused("Add an S3 destination first: that is where backups are kept.");
        }
        let (path, app_name) = (self.part(), self.service.app_name.clone());
        let read = task::spawn_blocking(move || {
            let identity = manifest(&path)?.ok_or(FOREIGN)?;
            if let Some(volume) = identity
                .volumes
                .iter()
                .find(|volume| !is_valid_name(&backups::volume_of(&app_name, &volume.name)))
            {
                return Err(format!("The name {} is too long for a volume here.", volume.name));
            }
            let members = members_of(&path, &identity)?;
            Ok::<_, String>((identity, members))
        })
        .await?;
        // Whoever completes it at the same time goes on with it, or is done with it already.
        let Some(checking) = Checking::new(self.uuid) else {
            return Ok(Ok(()));
        };
        let Some(now) = find(hub, self.uuid).await? else {
            return refused("The hub no longer has the file. Upload it again.");
        };
        self = now;
        if let Some(reason) = &self.ticket.refused {
            return refused(reason);
        }
        if self.ticket.backup.is_some() {
            return Ok(Ok(()));
        }
        let (identity, members) = match read {
            Ok(read) => read,
            Err(error) => {
                self.refuse(&error).await?;
                return refused(&error);
            }
        };
        if let Ok(comparison) = backup_compare::of(&identity, &self.service).await?
            && comparison.level > accepts
        {
            return Ok(Err(Incomplete::Differs(comparison)));
        }

        let hub = hub.clone();
        task::background(async move {
            let _checking = checking;
            let (path, volumes) = (self.part(), archives(&identity, &members));
            let checked = task::spawn_blocking(move || check_archives(&path, &volumes)).await?;
            if let Err(error) = checked {
                return self.refuse(&error).await;
            }

            if let Err(error) = self.store(&hub, identity, members).await {
                self.refuse(&format!("It could not be stored: {error}")).await?;
                return Err(error);
            }
            Ok(())
        })?;

        Ok(Ok(()))
    }

    async fn store(&mut self, hub: &Hub, identity: Identity, members: BTreeMap<String, Member>) -> laravel::Result<()> {
        let backup = backups::record_uploaded(&self.service, identity.clone()).await?;
        let folder = kept_in(hub, backup.uuid);
        let path = folder.join(KEPT);
        let moved = async {
            tokio::fs::create_dir_all(&folder).await?;
            tokio::fs::rename(self.part(), &path).await
        };
        if let Err(error) = moved.await {
            backup.delete().await?;
            return Err(error.into());
        }
        self.ticket.backup = Some(backup.uuid);
        self.save().await?;
        let files = files_of(&backup, &self.service.app_name, &identity, &members, &path);

        backups::store_uploaded(backup, files, folder)
    }

    async fn refuse(&mut self, reason: &str) -> laravel::Result<()> {
        let _ = tokio::fs::remove_file(self.part()).await;
        self.ticket.refused = Some(reason.to_owned());

        self.save().await
    }

    /// Lets go of what arrived. One that is being read goes on, and becomes a backup.
    pub async fn forget(self) {
        if self.state() == "checking" {
            return;
        }
        let _one = WRITING.lock().await;
        let _ = tokio::fs::remove_file(self.part()).await;
        let _ = tokio::fs::remove_file(self.ticket_path()).await;
    }
}

/// How the backup an upload became fares, and why no storage took it.
async fn in_storage(backup: Uuid) -> laravel::Result<(&'static str, Option<String>)> {
    let backup = Backup::query().filter(Backup::uuid.eq(backup)).first().await?;

    Ok(match backup {
        Some(backup) if backup.is_active() => ("storing", None),
        Some(backup) if backup.status == "failed" => ("unstored", operations::reason(backup.log.as_deref())),
        // Also one that was deleted since: nothing is left to follow.
        _ => ("stored", None),
    })
}

/// Keeps an upload in `CHECKING` until dropped, also when its work panics.
struct Checking(Uuid);

impl Checking {
    fn new(uuid: Uuid) -> Option<Self> {
        // Not `then_some`: dropping the one it made in vain would wait for this very lock.
        checking().insert(uuid).then(|| Self(uuid))
    }
}

impl Drop for Checking {
    fn drop(&mut self) {
        checking().remove(&self.0);
    }
}

fn checking() -> std::sync::MutexGuard<'static, HashSet<Uuid>> {
    CHECKING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The manifest at the start of the file, or `None` while not all of it is there.
fn manifest(path: &Path) -> Result<Option<Identity>, String> {
    use std::io::{Read, Seek, SeekFrom};

    let first = archive::first_member(path).map_err(|_| FOREIGN)?;
    let Some(first) = first else {
        return Ok(None);
    };
    if first.name != MANIFEST {
        return Err(FOREIGN.into());
    }
    if first.size > LARGEST_MANIFEST {
        return Err("Its manifest is too large to be one of Rizzy Hub's.".into());
    }
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut text = Vec::new();
    file.seek(SeekFrom::Start(first.offset))
        .and_then(|_| file.take(first.size).read_to_end(&mut text))
        .map_err(|e| e.to_string())?;
    if text.len() as u64 != first.size {
        return Ok(None);
    }

    let json: serde_json::Value = serde_json::from_slice(&text).map_err(|_| FOREIGN)?;
    if json["format"] != FORMAT {
        return Err(
            "Another version of Rizzy Hub made this backup, and this one can't read it. Update the hub.".into(),
        );
    }
    let identity: Identity =
        serde_json::from_value(json).map_err(|error| format!("Its manifest is damaged: {error}."))?;
    check_names(&identity)?;

    Ok(Some(identity))
}

/// The names become keys in the storage, volumes on a machine and lines of a column, so only the
/// plainest will do, and the files have to be called after them.
fn check_names(identity: &Identity) -> Result<(), String> {
    if identity.volumes.is_empty() {
        return Err("It holds no volume.".into());
    }
    let mut seen = HashSet::new();
    let volumes = identity
        .volumes
        .iter()
        .map(|volume| (&volume.name, &volume.file, volume_file(&volume.name)));
    for (name, file, expected) in volumes {
        if !is_valid_name(name) || *file != expected || !seen.insert(file) {
            return Err(format!(
                "Its manifest names a file no backup of Rizzy Hub has: {file:?}."
            ));
        }
    }
    for dump in &identity.databases {
        let name = dump.file.strip_prefix("dumps/").unwrap_or_default();
        if !is_valid_name(name) || !seen.insert(&dump.file) {
            return Err(format!(
                "Its manifest names a file no backup of Rizzy Hub has: {:?}.",
                dump.file
            ));
        }
    }

    Ok(())
}

/// Where each file is, once the tar holds exactly those its manifest names.
fn members_of(path: &Path, identity: &Identity) -> Result<BTreeMap<String, Member>, String> {
    let mut expected: BTreeMap<&str, u64> = identity
        .volumes
        .iter()
        .map(|volume| (volume.file.as_str(), volume.size))
        .chain(identity.databases.iter().map(|dump| (dump.file.as_str(), dump.size)))
        .collect();
    let mut members = BTreeMap::new();
    let found = archive::members(path).map_err(|error| format!("The file is damaged: {error}."))?;

    for (at, member) in found.into_iter().enumerate() {
        if at > 0 {
            match expected.remove(member.name.as_str()) {
                Some(size) if size == member.size => {}
                Some(size) => {
                    return Err(format!(
                        "{} is {} bytes large, and its manifest says {size}.",
                        member.name, member.size
                    ));
                }
                None => return Err(format!("It holds {:?}, which its manifest doesn't name.", member.name)),
            }
        }
        members.insert(member.name.clone(), member);
    }
    if let Some(missing) = expected.keys().next() {
        return Err(format!("{missing} is missing from it."));
    }

    Ok(members)
}

fn archives(identity: &Identity, members: &BTreeMap<String, Member>) -> Vec<Member> {
    identity
        .volumes
        .iter()
        .filter_map(|volume| members.get(&volume.file).cloned())
        .collect()
}

fn check_archives(path: &Path, volumes: &[Member]) -> Result<(), String> {
    for Member { name, offset, size } in volumes {
        let contents = archive::check_part(path, *offset, *size).map_err(|error| format!("{name}: {error}"))?;
        if let Some(special) = contents.special {
            return Err(format!(
                "{name} holds a device or a pipe, {special}. The hub takes none from outside."
            ));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_upload_is_checked_once_and_the_second_one_who_asks_does_not_wait() {
        let (done, is_done) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let uuid = Uuid::new_v4();
            let first = Checking::new(uuid);
            let second = Checking::new(uuid).is_some();
            let is_kept = checking().contains(&uuid);
            drop(first);
            done.send((second, is_kept, Checking::new(uuid).is_some())).unwrap();
        });

        let found = is_done.recv_timeout(Duration::from_secs(5));
        assert_eq!(found.expect("it waits for its own lock"), (false, true, true));
    }
}
