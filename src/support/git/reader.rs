//! One way to read a repository, whether an account at its provider answers or the `git` program.

use std::path::{Path, PathBuf};

use hub_ops::git::{Address, Branches, Contents, Entry, EntryKind, Fetched, Git};

use super::{GitError, MAX_FILE, MAX_TEXT, Origin, Snapshot, Source};
use crate::config::hub::Hub;
use crate::models::{GitProvider, Service};

pub struct Reader {
    access: Access,
}

enum Access {
    Account {
        provider: GitProvider,
        repository: String,
    },
    Address {
        git: Git,
        address: Address,
        /// Where the folders of its fetches go.
        folder: PathBuf,
    },
}

/// A repository at one commit.
pub struct Checkout<'a> {
    pub commit: String,
    files: Files<'a>,
}

enum Files<'a> {
    Account {
        provider: &'a GitProvider,
        repository: &'a str,
    },
    Fetched {
        fetched: Fetched,
        _scratch: Scratch,
    },
}

impl Reader {
    /// For the repository `service` deploys from.
    pub async fn of(hub: &Hub, service: &Service) -> Result<Self, GitError> {
        let Some(source) = service.source() else {
            return Err(GitError::Api(
                "The service doesn't deploy from a Git repository.".into(),
            ));
        };

        Self::new(hub, &source.origin).await
    }

    pub async fn new(hub: &Hub, origin: &Origin) -> Result<Self, GitError> {
        let access = match origin {
            Origin::Account {
                provider_id,
                repository,
            } => {
                let provider = match provider_id {
                    Some(id) => GitProvider::find(*id)
                        .await
                        .map_err(|error| GitError::Api(error.to_string()))?,
                    None => None,
                };
                let Some(provider) = provider else {
                    return Err(GitError::Api(
                        "The Git account this service deploys from is gone. Reconnect it.".into(),
                    ));
                };
                Access::Account {
                    provider,
                    repository: repository.clone(),
                }
            }
            Origin::Url(url) => Access::Address {
                git: hub.git(),
                address: Address::parse(url).map_err(|message| GitError::Api(message.into()))?,
                folder: hub.data_dir().join("builds"),
            },
        };

        Ok(Self { access })
    }

    pub async fn branches(&self) -> Result<Branches, GitError> {
        match &self.access {
            Access::Account { provider, repository } => provider.api().branches(repository).await,
            Access::Address { git, address, .. } => Ok(git.branches(address).await?),
        }
    }

    /// The newest commit of a branch.
    pub async fn newest(&self, branch: &str) -> Result<Checkout<'_>, GitError> {
        match &self.access {
            Access::Account { provider, repository } => Ok(Checkout {
                commit: provider.api().newest(repository, branch).await?,
                files: Files::Account { provider, repository },
            }),
            Access::Address { git, address, folder } => {
                let scratch = Scratch::in_folder(folder);
                let fetched = git.fetch_branch(address, branch, &scratch.0, Contents::Names).await?;

                Ok(Checkout::fetched(fetched, scratch))
            }
        }
    }

    /// A commit of the source's branch, which may have moved on since.
    pub async fn at(&self, source: &Source, commit: &str) -> Result<Checkout<'_>, GitError> {
        match &self.access {
            Access::Account { provider, repository } => Ok(Checkout {
                commit: commit.to_owned(),
                files: Files::Account { provider, repository },
            }),
            Access::Address { git, address, folder } => {
                let scratch = Scratch::in_folder(folder);
                let fetched = git
                    .fetch_commit(address, commit, &source.branch, &scratch.0, Contents::Names)
                    .await?;

                Ok(Checkout::fetched(fetched, scratch))
            }
        }
    }

    /// The Compose file at the branch's newest commit.
    pub async fn snapshot(&self, source: &Source) -> Result<Snapshot, GitError> {
        let checkout = self.newest(&source.branch).await?;
        let Some(compose) = checkout.text(&source.path).await? else {
            return Err(GitError::File(format!(
                "{} isn't in {} on {}.",
                source.path, source.origin, source.branch
            )));
        };

        Ok(Snapshot {
            commit: checkout.commit,
            compose,
        })
    }

    /// One file, or `None` where there is none. For more than one, ask `at` once.
    pub async fn file(&self, source: &Source, commit: &str, path: &str) -> Result<Option<Vec<u8>>, GitError> {
        self.at(source, commit).await?.file(path).await
    }

    /// Writes the repository as it stood at `commit` to `path`, as a gzipped tar with one top
    /// folder, and returns its size.
    pub async fn archive(&self, source: &Source, commit: &str, path: &Path) -> Result<u64, GitError> {
        match &self.access {
            Access::Account { provider, repository } => provider.api().archive(repository, commit, path).await,
            Access::Address { git, address, folder } => {
                let scratch = Scratch::in_folder(folder);
                let fetched = git
                    .fetch_commit(address, commit, &source.branch, &scratch.0, Contents::All)
                    .await?;

                Ok(fetched.archive(path).await?)
            }
        }
    }
}

impl Checkout<'_> {
    fn fetched(fetched: Fetched, scratch: Scratch) -> Self {
        Self {
            commit: fetched.commit.clone(),
            files: Files::Fetched {
                fetched,
                _scratch: scratch,
            },
        }
    }

    /// Everything in it, folders only where a provider names them.
    pub async fn entries(&self) -> Result<Vec<Entry>, GitError> {
        Ok(match &self.files {
            Files::Account { provider, repository } => provider.api().entries(repository, &self.commit).await?,
            Files::Fetched { fetched, .. } => fetched.entries().await?,
        })
    }

    /// The path of every file, sorted, without symlinks and submodules.
    pub async fn files(&self) -> Result<Vec<String>, GitError> {
        let mut files: Vec<String> = self
            .entries()
            .await?
            .into_iter()
            .filter(|entry| entry.kind == EntryKind::File)
            .map(|entry| entry.path)
            .collect();
        files.sort();

        Ok(files)
    }

    pub async fn file(&self, path: &str) -> Result<Option<Vec<u8>>, GitError> {
        match &self.files {
            Files::Account { provider, repository } => provider.api().file(repository, &self.commit, path).await,
            Files::Fetched { fetched, .. } => Ok(fetched.file(path, MAX_FILE).await?),
        }
    }

    /// Like `file`, for one a person edits.
    pub async fn text(&self, path: &str) -> Result<Option<String>, GitError> {
        let Some(bytes) = self.file(path).await? else {
            return Ok(None);
        };
        if bytes.len() > MAX_TEXT {
            return Err(GitError::File(format!("{path} is larger than 200 KB.")));
        }

        match String::from_utf8(bytes) {
            Ok(text) if !text.contains('\0') => Ok(Some(text)),
            _ => Err(GitError::File(format!("{path} isn't a text file."))),
        }
    }
}

/// A folder that goes when it is no longer needed, however that ends.
struct Scratch(PathBuf);

impl Scratch {
    fn in_folder(folder: &Path) -> Self {
        Self(folder.join(format!("git-{}", hub_ops::hex(8))))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
