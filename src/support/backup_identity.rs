//! What a backup belongs to: the service, its Compose file and repository, and what each volume
//! and dump holds. Kept on the backup's row and as `manifest.json` beside its files, so a backup
//! can still be told from another one when it comes back to this hub or to another.
//!
//! The Compose text, the values of variables and any hash of them stay out: the manifest is
//! meant to be downloaded, and a password's hash can be guessed at leisure.

use std::collections::BTreeMap;

use hub_ops::Stack;
use hub_ops::compose::VolumeKind;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::{GitProvider, Project, Service};
use crate::support::{databases, rollbacks};

/// The version of the manifest's form.
pub const FORMAT: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub format: u32,
    pub service: Origin,
    pub compose: ComposeFile,
    /// None for a Compose file written by hand.
    pub git: Option<Repository>,
    pub volumes: Vec<ArchivedVolume>,
    pub databases: Vec<DumpedDatabase>,
    /// The image of each Compose service, as its file names it.
    pub images: BTreeMap<String, String>,
    /// The names of the service's variables, never their values.
    pub variables: Vec<String>,
    pub created_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    pub uuid: String,
    pub name: String,
    pub app_name: String,
    pub project: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComposeFile {
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Repository {
    pub url: String,
    pub branch: String,
    pub path: String,
    pub commit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchivedVolume {
    /// As the Compose file calls it: `data`, not `wiki-ab12cd_data`.
    pub name: String,
    pub file: String,
    pub size: u64,
    pub used_by: Vec<Use>,
}

/// Where a Compose service mounts a volume.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Use {
    pub service: String,
    pub target: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DumpedDatabase {
    pub service: String,
    pub engine: String,
    pub version: Option<String>,
    pub file: String,
    pub size: u64,
}

/// What a service runs: the Compose file and variables its containers were made from, which an
/// edit or a failed deploy may have left behind.
pub struct Running {
    /// The service with the Compose file, variables and commit of that deploy, in memory only.
    pub service: Service,
    pub stack: Stack,
}

impl Running {
    /// Reads the current deployment, else the saved file, with the variables of the project's
    /// databases. The inner error says why the file can't be read.
    pub async fn of(service: &Service) -> laravel::Result<Result<Self, String>> {
        let mut service = service.clone();
        if let Some(current) = rollbacks::current(&service).await?
            && let Some(compose) = current.compose
        {
            service.compose = compose;
            service.env = current.env;
            service.commit = current.commit;
        }
        let stack = databases::links(&service).await?.stack(&service);

        Ok(match stack {
            Ok(stack) => Ok(Self { service, stack }),
            Err(error) => Err(error.to_string()),
        })
    }
}

impl Identity {
    /// `volumes` are the archived ones by the engine's names, with the sizes of their archives.
    pub async fn of(
        running: &Running,
        volumes: &[(String, u64)],
        databases: Vec<DumpedDatabase>,
        created_at: Timestamp,
    ) -> laravel::Result<Self> {
        let Running { service, stack } = running;
        let project = Project::find_or_fail(service.project_id).await?;

        Ok(Self {
            format: FORMAT,
            service: Origin {
                uuid: service.uuid.to_string(),
                name: service.name.clone(),
                app_name: service.app_name.clone(),
                project: project.name,
            },
            compose: ComposeFile {
                sha256: service.compose_version(),
            },
            git: repository(service).await?,
            volumes: volumes
                .iter()
                .map(|(volume, size)| archived(stack, volume, *size))
                .collect(),
            databases,
            images: stack
                .services
                .iter()
                .map(|service| (service.name.clone(), service.image.clone()))
                .collect(),
            variables: service.variables().into_keys().collect(),
            created_at,
        })
    }
}

fn archived(stack: &Stack, volume: &str, size: u64) -> ArchivedVolume {
    let name = stack.logical_name(volume).unwrap_or(volume);

    ArchivedVolume {
        name: name.to_owned(),
        file: format!("volumes/{name}.tar.gz"),
        size,
        used_by: stack
            .volumes
            .iter()
            .filter(|mount| mount.kind == VolumeKind::Named && mount.source == volume)
            .map(|mount| Use {
                service: mount.service.clone(),
                target: mount.target.clone(),
            })
            .collect(),
    }
}

/// The repository a service deploys from. An account that was disconnected since leaves only the
/// repository's name.
async fn repository(service: &Service) -> laravel::Result<Option<Repository>> {
    let (Some(branch), Some(path)) = (&service.branch, &service.compose_path) else {
        return Ok(None);
    };
    let url = match (&service.git_url, &service.repository) {
        (Some(url), _) => url.clone(),
        (None, Some(repository)) => {
            let account = match service.git_provider_id {
                Some(id) => GitProvider::find(id).await?,
                None => None,
            };
            match account {
                Some(account) => format!("{}/{repository}", account.base_url.trim_end_matches('/')),
                None => repository.clone(),
            }
        }
        (None, None) => return Ok(None),
    };

    Ok(Some(Repository {
        url,
        branch: branch.clone(),
        path: path.clone(),
        commit: service.commit.clone(),
    }))
}
