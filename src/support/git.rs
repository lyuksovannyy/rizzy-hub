//! Repositories, read through an account at GitHub or Forgejo or by their public address: which
//! ones a token sees, what is in them at a commit, and what a service puts in place of its files.

mod overrides;
mod reader;

use hmac::{Hmac, KeyInit, Mac};
use hub_ops::git::{Entry, EntryKind};
use laravel::http::client::{self, PendingRequest, Response};
use laravel::stream::TryStreamExt;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use tokio::io::AsyncWriteExt;
use url::Url;

use crate::models::GitProvider;

pub use overrides::{
    InForce, Opened, in_force, note_original, obstacle, overrides, restore_compose, restore_file, save_compose,
    save_file, version,
};
pub use reader::{Checkout, Reader};

/// A Compose file, or a file put in place of one of the repository's.
pub const MAX_TEXT: usize = 200_000;
/// Any file read out of a repository, an icon for example.
const MAX_FILE: usize = 256 * 1024;
/// Pages of a list that are read: up to 1000 repositories or branches on Forgejo, 2000 on GitHub.
const MAX_PAGES: u32 = 20;
/// A repository archive larger than this is refused rather than copied to a server.
const MAX_ARCHIVE: u64 = 512 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderKind {
    GitHub,
    Forgejo,
}

impl ProviderKind {
    pub const ALL: [Self; 2] = [Self::GitHub, Self::Forgejo];

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.slug() == value)
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::GitHub => "github",
            Self::Forgejo => "forgejo",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::GitHub => "GitHub",
            Self::Forgejo => "Forgejo",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error("{0}")]
    Api(String),
    /// The branch isn't there.
    #[error("{0}")]
    Branch(String),
    /// The file isn't there, or can't be used.
    #[error("{0}")]
    File(String),
    #[error("Couldn't reach the Git provider: {0}")]
    Http(#[from] client::Error),
}

impl From<hub_ops::git::GitError> for GitError {
    fn from(error: hub_ops::git::GitError) -> Self {
        match error {
            hub_ops::git::GitError::NoBranch(_) => Self::Branch(error.to_string()),
            error => Self::Api(error.to_string()),
        }
    }
}

/// How the hub gets at a repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    /// Through a connected account, `None` once that is gone. `repository` is `owner/name`.
    Account {
        provider_id: Option<u64>,
        repository: String,
    },
    /// By its public address, without an account.
    Url(String),
}

impl std::fmt::Display for Origin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Account { repository, .. } => repository,
            Self::Url(url) => url,
        })
    }
}

/// Whether both lead to one repository, by whatever account or address.
pub async fn is_same_repository(one: &Origin, other: &Origin) -> laravel::Result<bool> {
    let (one, other) = (place(one).await?, place(other).await?);

    Ok(one.is_some() && one == other)
}

/// The host and path of a repository. `None` once its account is gone: nobody can tell then.
async fn place(origin: &Origin) -> laravel::Result<Option<(String, String)>> {
    let address = match origin {
        Origin::Url(url) => url.clone(),
        Origin::Account {
            provider_id: Some(id),
            repository,
        } => match GitProvider::find(*id).await? {
            Some(provider) => format!("{}/{repository}", provider.base_url.trim_end_matches('/')),
            None => return Ok(None),
        },
        Origin::Account { provider_id: None, .. } => return Ok(None),
    };
    let rest = address.split_once("://").map_or(address.as_str(), |(_, rest)| rest);
    let path = rest.trim_end_matches('/').trim_end_matches(".git");

    Ok(path
        .split_once('/')
        .map(|(host, path)| (host.to_lowercase(), path.to_owned())))
}

/// A repository's branch and the Compose file in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub origin: Origin,
    pub branch: String,
    pub path: String,
}

impl Source {
    /// Refuses anything that isn't a plain branch and relative file path, so neither can steer an
    /// API request or a command somewhere else.
    pub fn new(origin: Origin, branch: &str, path: &str) -> Result<Self, GitError> {
        let branch = branch.trim();

        let branch_ok = !branch.is_empty()
            && branch.len() <= 200
            && !branch.starts_with(['-', '/'])
            && !branch.ends_with('/')
            && !branch.contains("..")
            && branch
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/'));
        if !branch_ok {
            return Err(GitError::Branch("That isn't a branch name.".into()));
        }

        Ok(Self {
            origin,
            branch: branch.to_owned(),
            path: file_path(path).map_err(|message| GitError::File(message.into()))?,
        })
    }
}

/// `owner/name` out of what was typed: that itself, or the repository's web address.
pub fn repository_name(typed: &str) -> Result<String, &'static str> {
    let typed = typed.trim();
    let name = match typed.split_once("://") {
        Some((_, rest)) => rest.split_once('/').map_or("", |(_, path)| path),
        None => typed,
    };
    let name = name.trim_end_matches('/').trim_end_matches(".git");

    match name.split_once('/') {
        Some((owner, repository)) if is_plain(owner) && is_plain(repository) => Ok(name.to_owned()),
        _ => Err("Use owner/name, like egor/blog, or the repository's web address."),
    }
}

/// A path inside a repository, without a leading `./`.
pub fn file_path(typed: &str) -> Result<String, &'static str> {
    let path = typed.trim().trim_start_matches("./");
    if path.len() > 300 || !path.split('/').all(is_plain) {
        return Err("Use a path inside the repository, like compose.yaml or deploy/compose.yaml.");
    }

    Ok(path.to_owned())
}

fn is_plain(part: &str) -> bool {
    !part.is_empty()
        && part.len() <= 100
        && part != "."
        && part != ".."
        && part
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// `compose.yaml`, `docker-compose.prod.yml` and what else Compose files are called.
pub fn is_compose_file(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or_default();
    let name = name.strip_prefix("docker-").unwrap_or(name);
    let middle = name
        .strip_prefix("compose")
        .and_then(|rest| rest.strip_suffix(".yaml").or_else(|| rest.strip_suffix(".yml")));

    middle.is_some_and(|middle| middle.is_empty() || middle.starts_with(['.', '-']))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Repository {
    pub full_name: String,
    pub default_branch: String,
    #[serde(default)]
    pub private: bool,
}

/// A Compose file as it stood at one commit, `None` where there was none.
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub commit: String,
    pub compose: Option<String>,
}

#[derive(Deserialize)]
struct Account {
    login: String,
}

#[derive(Deserialize)]
struct Commit {
    sha: String,
}

#[derive(Deserialize)]
struct Branch {
    name: String,
}

#[derive(Deserialize)]
struct Tree {
    tree: Vec<TreeEntry>,
    #[serde(default)]
    truncated: bool,
}

#[derive(Deserialize)]
struct TreeEntry {
    path: String,
    mode: String,
}

pub struct Api<'a> {
    kind: ProviderKind,
    base_url: &'a str,
    token: &'a str,
}

impl<'a> Api<'a> {
    pub fn new(kind: ProviderKind, base_url: &'a str, token: &'a str) -> Self {
        Self { kind, base_url, token }
    }

    /// The login the token belongs to. Connecting a provider calls this once.
    pub async fn account(&self) -> Result<String, GitError> {
        let response = self.request(&[&["user"]], &[])?.await?;

        Ok(json::<Account>(response, self.kind)?.login)
    }

    pub async fn repositories(&self) -> Result<(Vec<Repository>, bool), GitError> {
        let sort: &[(&str, &str)] = match self.kind {
            ProviderKind::GitHub => &[("sort", "updated")],
            ProviderKind::Forgejo => &[],
        };

        self.pages(&["user", "repos"], sort).await
    }

    /// The branches of a repository and the one it opens with.
    pub async fn branches(&self, repository: &str) -> Result<hub_ops::git::Branches, GitError> {
        let repo = repo(repository);
        let response = self.request(&[&repo], &[])?.await?;
        if response.status() == 404 {
            return Err(GitError::Api(format!(
                "There is no repository {repository} this token can see."
            )));
        }
        let about = json::<Repository>(response, self.kind)?;
        let (branches, _) = self.pages::<Branch>(&[&repo[..], &["branches"]].concat(), &[]).await?;

        Ok(hub_ops::git::Branches {
            default: Some(about.default_branch),
            all: branches.into_iter().map(|branch| branch.name).collect(),
        })
    }

    /// The newest commit of a branch.
    pub async fn newest(&self, repository: &str, branch: &str) -> Result<String, GitError> {
        let query: &[(&str, &str)] = match self.kind {
            ProviderKind::GitHub => &[("sha", branch), ("per_page", "1")],
            ProviderKind::Forgejo => &[("sha", branch), ("limit", "1"), ("stat", "false"), ("files", "false")],
        };
        let response = self.request(&[&repo(repository), &["commits"]], query)?.await?;
        if response.status() == 404 || response.status() == 409 {
            return Err(GitError::Branch(format!(
                "{repository} has no branch {branch} this token can see."
            )));
        }

        json::<Vec<Commit>>(response, self.kind)?
            .into_iter()
            .next()
            .map(|commit| commit.sha)
            .ok_or_else(|| GitError::Branch(format!("Branch {branch} has no commits.")))
    }

    /// Everything in the repository at `commit`.
    pub async fn entries(&self, repository: &str, commit: &str) -> Result<Vec<Entry>, GitError> {
        let mut found = Vec::new();
        for page in 1..=MAX_PAGES {
            let page = page.to_string();
            let query: &[(&str, &str)] = match self.kind {
                ProviderKind::GitHub => &[("recursive", "1")],
                ProviderKind::Forgejo => &[("recursive", "true"), ("per_page", "1000"), ("page", &page)],
            };
            let response = self
                .request(&[&repo(repository), &["git", "trees", commit]], query)?
                .await?;
            let part = json::<Tree>(response, self.kind)?;
            let more = part.truncated && !part.tree.is_empty();
            found.extend(part.tree.into_iter().map(|TreeEntry { path, mode }| Entry {
                path,
                kind: EntryKind::of(&mode),
            }));
            // GitHub leaves the rest of a huge tree out; Forgejo has it on the next page.
            if !more || self.kind == ProviderKind::GitHub {
                break;
            }
        }

        Ok(found)
    }

    /// A file at `commit`, or `None` where there is none.
    pub async fn file(&self, repository: &str, commit: &str, path: &str) -> Result<Option<Vec<u8>>, GitError> {
        let segments: Vec<&str> = path.split('/').collect();
        let request = match self.kind {
            ProviderKind::GitHub => self
                .request(&[&repo(repository), &["contents"], &segments], &[("ref", commit)])?
                .accept("application/vnd.github.raw+json"),
            ProviderKind::Forgejo => self.request(&[&repo(repository), &["raw"], &segments], &[("ref", commit)])?,
        };

        let response = request.stream().await?;
        if response.status() == 404 {
            return Ok(None);
        }
        if !response.successful() {
            return Err(refused(&response.into_response().await?, self.kind));
        }
        let mut chunks = response.chunks();
        let mut bytes = Vec::new();
        while let Some(chunk) = chunks.try_next().await? {
            bytes.extend_from_slice(&chunk);
            if bytes.len() > MAX_FILE {
                return Err(GitError::File(format!("{path} is larger than 256 KB.")));
            }
        }

        Ok(Some(bytes))
    }

    /// Downloads the repository as it stood at `commit` into `path`, as a gzipped tar with one
    /// top folder. The token never leaves the hub; the server gets the files, not the access.
    pub async fn archive(&self, repository: &str, commit: &str, path: &std::path::Path) -> Result<u64, GitError> {
        if commit.is_empty() || !commit.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(GitError::Api(format!("`{commit}` isn't a commit.")));
        }
        let file = format!("{commit}.tar.gz");
        let repo = repo(repository);
        let segments: [&[&str]; 2] = match self.kind {
            ProviderKind::GitHub => [&repo, &["tarball", commit]],
            ProviderKind::Forgejo => [&repo, &["archive", &file]],
        };

        let response = self
            .request(&segments, &[])?
            .accept("*/*")
            .timeout(std::time::Duration::from_secs(120))
            .stream()
            .await?;
        if !response.successful() {
            return Err(GitError::Api(format!(
                "{} answered {} for the repository archive.",
                self.kind.label(),
                response.status().as_u16()
            )));
        }

        let mut chunks = response.chunks();
        let mut out = tokio::fs::File::create(path)
            .await
            .map_err(|e| GitError::Api(format!("Couldn't save the repository archive: {e}")))?;
        let mut size = 0u64;
        while let Some(chunk) = chunks.try_next().await? {
            size += chunk.len() as u64;
            if size > MAX_ARCHIVE {
                return Err(GitError::Api(format!("{repository} is larger than 512 MB.")));
            }
            out.write_all(&chunk)
                .await
                .map_err(|e| GitError::Api(format!("Couldn't save the repository archive: {e}")))?;
        }
        out.flush()
            .await
            .map_err(|e| GitError::Api(format!("Couldn't save the repository archive: {e}")))?;

        Ok(size)
    }

    /// Every row of a paged list, and whether there are more than the hub reads.
    async fn pages<T: serde::de::DeserializeOwned>(
        &self,
        path: &[&str],
        also: &[(&str, &str)],
    ) -> Result<(Vec<T>, bool), GitError> {
        let size = match self.kind {
            ProviderKind::GitHub => ("per_page", "100"),
            ProviderKind::Forgejo => ("limit", "50"),
        };

        let mut found = Vec::new();
        for page in 1..=MAX_PAGES {
            let page = page.to_string();
            let query = [&[size, ("page", page.as_str())], also].concat();
            let response = self.request(&[path], &query)?.await?;
            let more = response
                .header("link")
                .is_some_and(|links| links.contains("rel=\"next\""));
            found.extend(json::<Vec<T>>(response, self.kind)?);
            if !more {
                return Ok((found, false));
            }
        }

        Ok((found, true))
    }

    /// Path segments are encoded one by one, so a name can never add a segment of its own.
    fn request(&self, segments: &[&[&str]], query: &[(&str, &str)]) -> Result<PendingRequest, GitError> {
        let mut url = api_root(self.kind, self.base_url)?;
        url.path_segments_mut()
            .map_err(|_| GitError::Api("That provider URL can't be used.".into()))?
            .pop_if_empty()
            .extend(segments.iter().flat_map(|part| part.iter()));
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }

        let request = client::get(url.as_str()).token(self.token).accept_json();
        Ok(match self.kind {
            ProviderKind::GitHub => request.header("x-github-api-version", "2022-11-28"),
            ProviderKind::Forgejo => request,
        })
    }
}

/// Where a repository, checked by `repository_name`, is in the API.
fn repo(repository: &str) -> [&str; 3] {
    let (owner, name) = repository.split_once('/').unwrap_or((repository, ""));

    ["repos", owner, name]
}

/// `https://github.com` and similar web addresses as entered, without a trailing slash.
pub fn normalize_base_url(kind: ProviderKind, value: &str) -> Result<String, &'static str> {
    let value = value.trim().trim_end_matches('/');
    let value = match (kind, value.is_empty()) {
        (ProviderKind::GitHub, true) => "https://github.com",
        (ProviderKind::Forgejo, true) => return Err("Enter the Forgejo address, like https://git.example.com."),
        _ => value,
    };

    let url = Url::parse(value).map_err(|_| "That isn't a URL.")?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err("Use an http:// or https:// address.");
    }
    if url.query().is_some() || url.fragment().is_some() || !url.username().is_empty() {
        return Err("Use the bare address, without a query, fragment or login.");
    }

    Ok(value.to_owned())
}

fn api_root(kind: ProviderKind, base_url: &str) -> Result<Url, GitError> {
    let root = match kind {
        ProviderKind::GitHub if base_url == "https://github.com" => "https://api.github.com".to_owned(),
        ProviderKind::GitHub => format!("{base_url}/api/v3"),
        ProviderKind::Forgejo => format!("{base_url}/api/v1"),
    };

    Url::parse(&root).map_err(|_| GitError::Api("That provider URL can't be used.".into()))
}

fn json<T: serde::de::DeserializeOwned>(response: Response, kind: ProviderKind) -> Result<T, GitError> {
    if !response.successful() {
        return Err(refused(&response, kind));
    }

    response
        .json::<T>()
        .map_err(|_| GitError::Api(format!("{} sent an answer the hub doesn't understand.", kind.label())))
}

fn refused(response: &Response, kind: ProviderKind) -> GitError {
    let message = response
        .json::<serde_json::Value>()
        .ok()
        .and_then(|body| body["message"].as_str().map(str::to_owned))
        .unwrap_or_default();

    match response.status().as_u16() {
        401 => GitError::Api(format!("{} refused the token. {message}", kind.label())),
        403 => GitError::Api(format!("The token isn't allowed to do this. {message}")),
        status => GitError::Api(format!("{} answered {status}. {message}", kind.label())),
    }
}

/// Checks a push webhook's HMAC-SHA256 signature: GitHub's `sha256=<hex>` or Forgejo's bare hex.
pub fn signature_matches(secret: &str, body: &[u8], signature: &str) -> bool {
    let signature = signature.trim();
    let hex = signature.strip_prefix("sha256=").unwrap_or(signature);
    let Ok(expected) = hex::decode(hex) else {
        return false;
    };

    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC takes any key length");
    mac.update(body);
    mac.verify_slice(&expected).is_ok()
}

/// The branch a push event updated, or `None` for tags and deletions.
pub fn pushed_branch(payload: &serde_json::Value) -> Option<&str> {
    let branch = payload["ref"].as_str()?.strip_prefix("refs/heads/")?;
    let deleted = payload["deleted"].as_bool().unwrap_or(false)
        || payload["after"]
            .as_str()
            .is_some_and(|after| after.chars().all(|c| c == '0'));

    (!deleted).then_some(branch)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sources_refuse_anything_that_could_leave_the_repository() {
        let source = |branch, path| Source::new(Origin::Url("https://git.home.lan/egor/blog".into()), branch, path);

        assert_eq!(repository_name("egor/blog.git"), Ok("egor/blog".to_owned()));
        assert_eq!(
            repository_name("https://git.home.lan/egor/blog.git"),
            Ok("egor/blog".to_owned())
        );
        for name in ["egor", "egor/blog/x", "../blog", ""] {
            assert!(repository_name(name).is_err(), "{name}");
        }
        assert_eq!(
            source("feature/x", "./deploy/compose.yml").unwrap().path,
            "deploy/compose.yml"
        );
        for branch in ["-x", "a..b", "", "/x", "a b"] {
            assert!(
                matches!(source(branch, "compose.yaml"), Err(GitError::Branch(_))),
                "{branch}"
            );
        }
        for path in ["../etc/passwd", "/etc/passwd", "a?b", "a//b", ""] {
            assert!(matches!(source("main", path), Err(GitError::File(_))), "{path}");
        }
    }

    #[test]
    fn compose_files_are_known_by_their_name() {
        for path in [
            "compose.yaml",
            "docker-compose.yml",
            "deploy/compose.prod.yml",
            "docker-compose-dev.yaml",
        ] {
            assert!(is_compose_file(path), "{path}");
        }
        for path in [
            "composer.yaml",
            "compose.json",
            "compose/app.yaml",
            "my-compose.yaml",
            "compose",
        ] {
            assert!(!is_compose_file(path), "{path}");
        }
    }

    #[test]
    fn signatures_are_checked_against_the_body() {
        let secret = "s3cret";
        let body = br#"{"ref":"refs/heads/main"}"#;
        let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).unwrap();
        mac.update(body);
        let good = hex::encode(mac.finalize().into_bytes());

        assert!(signature_matches(secret, body, &format!("sha256={good}")));
        assert!(signature_matches(secret, body, &good));
        assert!(!signature_matches("other", body, &good));
        assert!(!signature_matches(secret, b"{}", &good));
        assert!(!signature_matches(secret, body, "sha256=zz"));
        assert!(!signature_matches(secret, body, ""));
    }

    #[test]
    fn only_branch_pushes_count() {
        let push = serde_json::json!({ "ref": "refs/heads/main", "after": "abc123" });
        let tag = serde_json::json!({ "ref": "refs/tags/v1", "after": "abc123" });
        let deleted = serde_json::json!({ "ref": "refs/heads/main", "after": "0000000000", "deleted": true });

        assert_eq!(pushed_branch(&push), Some("main"));
        assert_eq!(pushed_branch(&tag), None);
        assert_eq!(pushed_branch(&deleted), None);
    }

    #[test]
    fn base_urls_are_plain_web_addresses() {
        assert_eq!(
            normalize_base_url(ProviderKind::GitHub, "").unwrap(),
            "https://github.com"
        );
        assert_eq!(
            normalize_base_url(ProviderKind::Forgejo, "https://git.home.lan/").unwrap(),
            "https://git.home.lan"
        );
        assert!(normalize_base_url(ProviderKind::Forgejo, "").is_err());
        assert!(normalize_base_url(ProviderKind::Forgejo, "ftp://x").is_err());
        assert!(normalize_base_url(ProviderKind::Forgejo, "https://u:p@git.lan").is_err());
    }
}
