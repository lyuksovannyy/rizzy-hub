//! Backups somebody brings: the tar `backup_downloads` sends out, from this hub or another.
//!
//! It arrives in parts and is kept as `uploads/<uuid>.part` with a `.json` beside it, so an upload
//! goes on where it broke off. Its manifest is the first file in it, so what doesn't fit shows after
//! the first part. Nothing in it is trusted: no path is taken from the manifest, and every archive is
//! read to its end before a backup is recorded.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};

use hub_ops::archive::{self, Member};
use hub_ops::is_valid_name;
use laravel::str::Uuid;
use laravel::task;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;

use crate::config::hub::Hub;
use crate::models::Service;
use crate::support::backup_compare::{self, Comparison};
use crate::support::backup_downloads::MANIFEST;
use crate::support::backup_identity::{FORMAT, Identity, volume_file};
use crate::support::backups::{self, Local, human_size};

/// How much of the file one request brings.
pub const PART_SIZE: usize = 8 * 1024 * 1024;

const LARGEST_MANIFEST: u64 = 1024 * 1024;

/// Left free on the hub's disk, which holds its database too.
const RESERVE: u64 = 512 * 1024 * 1024;

const FOREIGN: &str = "This file is not a backup that was downloaded from Rizzy Hub.";

/// One part at a time: two for the same place would both find it free.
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
    /// `receiving`, `checking`, `refused` or `stored`.
    pub state: &'static str,
    pub error: Option<String>,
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

/// Makes room for a file of `size` bytes. The inner error says why there is none.
pub async fn begin(hub: &Hub, service: &Service, size: u64) -> laravel::Result<Result<Upload, String>> {
    if !backups::has_destinations().await? {
        return Ok(Err(
            "Add an S3 destination first: that is where backups are kept.".into()
        ));
    }
    let folder = hub.data_dir().join("uploads");
    tokio::fs::create_dir_all(&folder).await?;
    let room = archive::room_at(&folder)?.saturating_sub(RESERVE);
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

    Ok(Ok(upload))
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

        let mut part = tokio::fs::OpenOptions::new().append(true).open(self.part()).await?;
        let written = async {
            part.write_all(bytes).await?;
            part.flush().await
        }
        .await;
        if let Err(error) = written {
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
        let state = self.state();
        let comparison = match state {
            "receiving" | "checking" => match self.identity().await {
                Ok(Some(identity)) => match backup_compare::of(&identity, &self.service).await? {
                    Ok(comparison) => Some(comparison),
                    // A service without a readable file can be given one later.
                    Err(_) => None,
                },
                Ok(None) => None,
                Err(error) => return Ok(Err(error)),
            },
            _ => None,
        };

        Ok(Ok(Progress {
            received: match state {
                "stored" | "refused" => self.ticket.size,
                _ => self.received().await,
            },
            size: self.ticket.size,
            state,
            error: self.ticket.refused.clone(),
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
    /// minutes to read. The inner error says what is wrong with it from the outside.
    pub async fn complete(mut self, hub: &Hub) -> laravel::Result<Result<(), String>> {
        match self.state() {
            "receiving" => {}
            "refused" => return Ok(Err(self.ticket.refused.unwrap_or_default())),
            _ => return Ok(Ok(())),
        }
        if self.received().await != self.ticket.size {
            return Ok(Err("Not all of the file has arrived.".into()));
        }
        if !backups::has_destinations().await? {
            return Ok(Err(
                "Add an S3 destination first: that is where backups are kept.".into()
            ));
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
        let (identity, members) = match read {
            Ok(read) => read,
            Err(error) => {
                self.refuse(&error).await?;
                return Ok(Err(error));
            }
        };
        let Some(checking) = Checking::new(self.uuid) else {
            return Ok(Ok(()));
        };

        let workdir = hub.data_dir().join("backups").join(format!("upload-{}", self.uuid));
        task::background(async move {
            let _checking = checking;
            let (path, volumes) = (self.part(), archives(&identity, &members));
            let checked = task::spawn_blocking(move || check_archives(&path, &volumes)).await?;
            if let Err(error) = checked {
                return self.refuse(&error).await;
            }

            if let Err(error) = self.store(identity, members, workdir).await {
                self.refuse(&format!("It could not be stored: {error}")).await?;
                return Err(error);
            }
            Ok(())
        })?;

        Ok(Ok(()))
    }

    async fn store(
        &mut self,
        identity: Identity,
        members: BTreeMap<String, Member>,
        workdir: PathBuf,
    ) -> laravel::Result<()> {
        tokio::fs::create_dir_all(&workdir).await?;
        let path = workdir.join("backup.tar");
        tokio::fs::rename(self.part(), &path).await?;

        let app_name = self.service.app_name.clone();
        let named = identity.clone();
        let backup = backups::keep_uploaded(
            &self.service,
            identity,
            move |backup| {
                let volumes = named.volumes.iter().map(|volume| {
                    let key = backup.key(&backups::volume_of(&app_name, &volume.name));
                    (volume.file.clone(), key)
                });
                let dumps = named.databases.iter().map(|dump| {
                    let key = backup.dump_key(dump.file.trim_start_matches("dumps/"));
                    (dump.file.clone(), key)
                });
                std::iter::once((MANIFEST.to_owned(), backup.manifest_key()))
                    .chain(volumes)
                    .chain(dumps)
                    .map(|(file, key)| {
                        let Member { offset, size, .. } = members[&file];
                        let path = path.clone();
                        (key, Local { path, offset, size })
                    })
                    .collect()
            },
            workdir,
        )
        .await?;
        self.ticket.backup = Some(backup.uuid);

        self.save().await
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

/// Keeps an upload in `CHECKING` until dropped, also when its work panics.
struct Checking(Uuid);

impl Checking {
    fn new(uuid: Uuid) -> Option<Self> {
        checking().insert(uuid).then_some(Self(uuid))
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
