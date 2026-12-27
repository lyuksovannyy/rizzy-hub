use laravel::config::Section;
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::config::hub::Hub;
use crate::http::handlers::service_git_sources::origin;
use crate::support::git::{self, GitError, Reader};

#[laravel::query]
pub struct RepositoryQuery {
    pub git_provider: Option<String>,
    pub repository: Option<String>,
    pub git_url: Option<String>,
    /// Empty means the one the repository opens with.
    pub branch: Option<String>,
}

/// The branches of a repository and the Compose files on one of them, for the form that picks a
/// source. A failure is an answer too, beside whatever could be read.
pub async fn index(hub: Section<Hub>, Query(asked): Query<RepositoryQuery>) -> laravel::Result<Json<Value>> {
    let origin = origin(
        asked.git_provider.as_deref(),
        asked.repository.as_deref(),
        asked.git_url.as_deref(),
    )
    .await?;
    let reader = match origin {
        Ok(origin) => Reader::new(&hub, &origin).await,
        Err((_, message)) => Err(GitError::Api(message.into())),
    };
    let branches = match &reader {
        Ok(reader) => reader.branches().await,
        Err(error) => Err(GitError::Api(error.to_string())),
    };
    let (reader, branches) = match (reader, branches) {
        (Ok(reader), Ok(branches)) => (reader, branches),
        (_, Err(error)) | (Err(error), _) => return Ok(answer(None, Vec::new(), Err(error))),
    };

    let branch = asked
        .branch
        .filter(|branch| !branch.trim().is_empty())
        .or(branches.default);
    let files = match &branch {
        Some(branch) => compose_files(&reader, branch).await,
        None => Err(GitError::Branch(
            "The repository is empty: it has no branch yet.".into(),
        )),
    };

    Ok(answer(branch, branches.all, files))
}

/// Those at the top of the repository first.
async fn compose_files(reader: &Reader, branch: &str) -> Result<Vec<String>, GitError> {
    let mut files = reader.newest(branch.trim()).await?.files().await?;
    files.retain(|path| git::is_compose_file(path) && git::file_path(path).is_ok());
    files.sort_by_key(|path| (path.matches('/').count(), path.len()));

    Ok(files)
}

fn answer(branch: Option<String>, branches: Vec<String>, files: Result<Vec<String>, GitError>) -> Json<Value> {
    let (files, error) = match files {
        Ok(files) => (files, None),
        Err(error) => (Vec::new(), Some(error.to_string())),
    };

    Json(json!({ "branch": branch, "branches": branches, "compose_files": files, "error": error }))
}
