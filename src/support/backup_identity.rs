//! What a backup belongs to: the service, its Compose file and repository, and what each volume
//! and dump holds. Kept on the backup's row and as `manifest.json` beside its files, so a backup
//! can still be told from another one when it comes back to this hub or to another.
//!
//! The Compose text, the values of variables and any hash of them stay out: the manifest is
//! meant to be downloaded, and a password's hash can be guessed at leisure.

use std::collections::BTreeMap;

use hub_ops::Stack;
use hub_ops::compose::VolumeKind;
use laravel::db::Json;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::{Backup, Deployment, GitProvider, Project, Service};
use crate::support::{databases, deploys};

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
    /// Put together later from the row of a backup that was made without one: it knows the volumes,
    /// and next to nothing of the rest.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub legacy: bool,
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

/// What a service runs, or ran until it was stopped: the Compose file and variables its containers
/// and volumes were made from, which an edit or a failed deploy may have left behind.
pub struct Running {
    /// The service with the Compose file, variables and commit of that deploy, in memory only.
    pub service: Service,
    pub stack: Stack,
    /// Where that Compose file came from. None for one written by hand, and when nobody knows.
    pub repository: Option<Repository>,
}

impl Running {
    /// Reads the last good deploy, else the saved file, with the variables of the project's
    /// databases. The inner error says why the file can't be read.
    pub async fn of(service: &Service) -> laravel::Result<Result<Self, String>> {
        let mut service = service.clone();
        let repository = match last_good(&service).await? {
            Some((deployment, compose)) => {
                let repository = deployed_from(&service, &deployment).await?;
                service.compose = compose;
                service.env = deployment.env;
                service.commit = deployment.commit;
                repository
            }
            None => Repository::of(&service).await?,
        };
        let stack = databases::links(&service).await?.stack(&service);

        Ok(match stack {
            Ok(stack) => Ok(Self {
                service,
                stack,
                repository,
            }),
            Err(error) => Err(error.to_string()),
        })
    }
}

/// The deploy the service's volumes belong to, with its Compose file. A Stop takes nothing away
/// from it. A restore does: its volumes go with the saved file, maybe on another machine.
async fn last_good(service: &Service) -> laravel::Result<Option<(Deployment, String)>> {
    let good = |action: &str| {
        Deployment::query()
            .filter(Deployment::service_id.eq(service.id))
            .filter(Deployment::action.eq(action))
            .filter(Deployment::status.eq("succeeded"))
    };
    let Some(mut deployment) = good("deploy").order_by(Deployment::id.desc()).first().await? else {
        return Ok(None);
    };
    if deployment.server_id != service.server_id
        || good("restore")
            .filter(Deployment::id.gt(deployment.id))
            .exists()
            .await?
    {
        return Ok(None);
    }

    Ok(deployment.compose.take().map(|compose| (deployment, compose)))
}

/// The repository `deployment` took its Compose file from. A row from before the hub noted that
/// goes by the saved one, as long as that is still at the same commit.
async fn deployed_from(saved: &Service, deployment: &Deployment) -> laravel::Result<Option<Repository>> {
    if let Some(Json(repository)) = &deployment.git_source {
        return Ok(Some(repository.clone()));
    }
    // What a rollback saves has the old commit beside whatever repository the service has now.
    if deployment.commit.is_none() || deployment.commit != saved.commit || deployment.restores_id.is_some() {
        return Ok(None);
    }

    Repository::of(saved).await
}

impl Identity {
    /// `volumes` are the archived ones by the engine's names, with the sizes of their archives.
    pub async fn of(
        running: &Running,
        volumes: &[(String, u64)],
        databases: Vec<DumpedDatabase>,
        created_at: Timestamp,
    ) -> laravel::Result<Self> {
        let Running {
            service,
            stack,
            repository,
        } = running;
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
            git: repository.clone(),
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
            legacy: false,
        })
    }

    /// The service as it is saved, which is what the deploy after a restore runs. The inner error
    /// says why its Compose file can't be read.
    pub async fn of_saved(service: &Service) -> laravel::Result<Result<Self, String>> {
        if service.is_blank() {
            return Ok(Err(deploys::BLANK.into()));
        }
        let stack = match databases::links(service).await?.stack(service) {
            Ok(stack) => stack,
            Err(error) => return Ok(Err(format!("Could not read the Compose file: {error}"))),
        };
        let volumes: Vec<(String, u64)> = stack
            .backed_up_volumes()
            .into_iter()
            .map(|volume| (volume, 0))
            .collect();
        let saved = Running {
            repository: Repository::of(service).await?,
            service: service.clone(),
            stack,
        };

        Self::of(&saved, &volumes, Vec::new(), laravel::now().timestamp())
            .await
            .map(Ok)
    }

    /// What `backup` belongs to, as far as its row knows. The sizes are those of its files, in the
    /// order of `volume_names` and `dump_names`.
    pub async fn of_row(backup: &Backup, volumes: &[u64], dumps: &[u64]) -> laravel::Result<Self> {
        if let Some(Json(identity)) = &backup.identity {
            return Ok(identity.clone());
        }
        let service = Service::find_or_fail(backup.service_id).await?;
        let project = Project::find_or_fail(service.project_id).await?;
        let size = |sizes: &[u64], at: usize| sizes.get(at).copied().unwrap_or_default();

        Ok(Self {
            format: FORMAT,
            service: Origin {
                uuid: service.uuid.to_string(),
                name: service.name.clone(),
                app_name: service.app_name.clone(),
                project: project.name,
            },
            compose: ComposeFile { sha256: String::new() },
            git: None,
            volumes: backup
                .volume_names()
                .into_iter()
                .enumerate()
                .map(|(at, volume)| {
                    let name = logical_name(&service.app_name, volume);
                    ArchivedVolume {
                        name: name.to_owned(),
                        file: volume_file(name),
                        size: size(volumes, at),
                        used_by: Vec::new(),
                    }
                })
                .collect(),
            databases: backup
                .dump_names()
                .into_iter()
                .enumerate()
                .map(|(at, file)| DumpedDatabase {
                    service: String::new(),
                    engine: String::new(),
                    version: None,
                    file: format!("dumps/{file}"),
                    size: size(dumps, at),
                })
                .collect(),
            images: BTreeMap::new(),
            variables: Vec::new(),
            created_at: backup.created_at,
            legacy: true,
        })
    }
}

/// `data` of `wiki-ab12cd_data`, as `Stack::logical_name` has it.
fn logical_name<'a>(app_name: &str, volume: &'a str) -> &'a str {
    volume
        .strip_prefix(app_name)
        .and_then(|rest| rest.strip_prefix('_'))
        .filter(|name| !name.is_empty())
        .unwrap_or(volume)
}

/// Where a downloaded backup keeps the archive of a volume, by the name its Compose file has for it.
pub fn volume_file(name: &str) -> String {
    format!("volumes/{name}.tar.gz")
}

fn archived(stack: &Stack, volume: &str, size: u64) -> ArchivedVolume {
    let name = stack.logical_name(volume).unwrap_or(volume);

    ArchivedVolume {
        name: name.to_owned(),
        file: volume_file(name),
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

impl Repository {
    /// The repository a service deploys from. An account that was disconnected since leaves only the
    /// repository's name.
    pub async fn of(service: &Service) -> laravel::Result<Option<Self>> {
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

        Ok(Some(Self {
            url,
            branch: branch.clone(),
            path: path.clone(),
            commit: service.commit.clone(),
        }))
    }
}
