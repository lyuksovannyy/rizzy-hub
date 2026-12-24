//! GitHub and Forgejo behind one set of calls: who a token belongs to, which repositories it
//! sees, and a branch's Compose file pinned to the commit it was read at.

use hmac::{Hmac, KeyInit, Mac};
use laravel::http::client::{self, PendingRequest, Response};
use laravel::stream::TryStreamExt;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use tokio::io::AsyncWriteExt;
use url::Url;

const MAX_COMPOSE: usize = 200_000;
/// Pages of repositories read for the picker: up to 1000 on Forgejo, 2000 on GitHub.
const MAX_REPOSITORY_PAGES: u32 = 20;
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
    #[error("Couldn't reach the Git provider: {0}")]
    Http(#[from] client::Error),
}

/// A repository's branch and the Compose file in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    /// `owner/name`.
    pub repository: String,
    pub branch: String,
    pub path: String,
}

impl Source {
    /// Refuses anything that isn't a plain repository name, branch and relative file path, so
    /// none of them can steer the API request somewhere else.
    pub fn new(repository: &str, branch: &str, path: &str) -> Result<Self, &'static str> {
        let repository = repository.trim();
        let repository = match repository.split_once("://") {
            Some((_, rest)) => rest.split_once('/').map_or("", |(_, path)| path),
            None => repository,
        };
        let repository = repository.trim_end_matches('/').trim_end_matches(".git");
        let branch = branch.trim();
        let path = path.trim().trim_start_matches("./");

        let plain = |part: &str| {
            !part.is_empty()
                && part.len() <= 100
                && part != "."
                && part != ".."
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        };

        match repository.split_once('/') {
            Some((owner, name)) if plain(owner) && plain(name) => {}
            _ => return Err("Use owner/name, like egor/blog, or the repository's web address."),
        }

        let branch_ok = !branch.is_empty()
            && branch.len() <= 200
            && !branch.starts_with(['-', '/'])
            && !branch.ends_with('/')
            && !branch.contains("..")
            && branch
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/'));
        if !branch_ok {
            return Err("That isn't a branch name.");
        }

        if path.len() > 300 || !path.split('/').all(plain) {
            return Err("Use a path inside the repository, like compose.yaml or deploy/compose.yaml.");
        }

        Ok(Self {
            repository: repository.to_owned(),
            branch: branch.to_owned(),
            path: path.to_owned(),
        })
    }

    fn owner_and_name(&self) -> (&str, &str) {
        self.repository.split_once('/').expect("validated as owner/name")
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Repository {
    pub full_name: String,
    pub default_branch: String,
    #[serde(default)]
    pub private: bool,
}

/// A Compose file as it stood at one commit.
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub commit: String,
    pub compose: String,
}

#[derive(Deserialize)]
struct Account {
    login: String,
}

#[derive(Deserialize)]
struct Commit {
    sha: String,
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
        let (size, sort) = match self.kind {
            ProviderKind::GitHub => (("per_page", "100"), Some(("sort", "updated"))),
            ProviderKind::Forgejo => (("limit", "50"), None),
        };

        let mut found = Vec::new();
        for page in 1..=MAX_REPOSITORY_PAGES {
            let page = page.to_string();
            let query: Vec<(&str, &str)> = [size, ("page", &page)].into_iter().chain(sort).collect();
            let response = self.request(&[&["user", "repos"]], &query)?.await?;
            let more = response
                .header("link")
                .is_some_and(|links| links.contains("rel=\"next\""));
            found.extend(json::<Vec<Repository>>(response, self.kind)?);
            if !more {
                return Ok((found, false));
            }
        }

        Ok((found, true))
    }

    /// The branch's newest commit and the Compose file in it.
    pub async fn snapshot(&self, source: &Source) -> Result<Snapshot, GitError> {
        let (owner, name) = source.owner_and_name();
        let repo = ["repos", owner, name];

        let query: &[(&str, &str)] = match self.kind {
            ProviderKind::GitHub => &[("sha", &source.branch), ("per_page", "1")],
            ProviderKind::Forgejo => &[
                ("sha", &source.branch),
                ("limit", "1"),
                ("stat", "false"),
                ("files", "false"),
            ],
        };
        let response = self.request(&[&repo, &["commits"]], query)?.await?;
        if response.status() == 404 || response.status() == 409 {
            return Err(GitError::Api(format!(
                "{} has no branch {} this token can see.",
                source.repository, source.branch
            )));
        }
        let commit = json::<Vec<Commit>>(response, self.kind)?
            .into_iter()
            .next()
            .ok_or_else(|| GitError::Api(format!("Branch {} has no commits.", source.branch)))?
            .sha;

        let path: Vec<&str> = source.path.split('/').collect();
        let file = match self.kind {
            ProviderKind::GitHub => self
                .request(&[&repo, &["contents"], &path], &[("ref", &commit)])?
                .accept("application/vnd.github.raw+json"),
            ProviderKind::Forgejo => self.request(&[&repo, &["raw"], &path], &[("ref", &commit)])?,
        };
        let response = file.await?;
        if response.status() == 404 {
            return Err(GitError::Api(format!(
                "{} isn't in {} on {}.",
                source.path, source.repository, source.branch
            )));
        }
        if !response.successful() {
            return Err(refused(&response, self.kind));
        }
        if response.bytes().len() > MAX_COMPOSE {
            return Err(GitError::Api(format!("{} is larger than 200 KB.", source.path)));
        }
        let compose = std::str::from_utf8(response.bytes())
            .map_err(|_| GitError::Api(format!("{} isn't a text file.", source.path)))?
            .to_owned();

        Ok(Snapshot { commit, compose })
    }

    /// Downloads the repository as it stood at `commit` into `path`, as a gzipped tar with one
    /// top folder. The token never leaves the hub; the server gets the files, not the access.
    pub async fn archive(&self, source: &Source, commit: &str, path: &std::path::Path) -> Result<u64, GitError> {
        if commit.is_empty() || !commit.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(GitError::Api(format!("`{commit}` isn't a commit.")));
        }
        let (owner, name) = source.owner_and_name();
        let file = format!("{commit}.tar.gz");
        let segments: [&[&str]; 2] = match self.kind {
            ProviderKind::GitHub => [&["repos", owner, name], &["tarball", commit]],
            ProviderKind::Forgejo => [&["repos", owner, name], &["archive", &file]],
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
                return Err(GitError::Api(format!("{} is larger than 512 MB.", source.repository)));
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
        assert!(Source::new("egor/blog", "main", "compose.yaml").is_ok());
        assert!(Source::new("egor/blog.git", "feature/x", "./deploy/compose.yml").is_ok());
        assert_eq!(
            Source::new("https://git.home.lan/egor/blog.git", "main", "compose.yaml")
                .unwrap()
                .repository,
            "egor/blog"
        );
        assert!(Source::new("egor", "main", "compose.yaml").is_err());
        assert!(Source::new("egor/blog/x", "main", "compose.yaml").is_err());
        assert!(Source::new("../blog", "main", "compose.yaml").is_err());
        assert!(Source::new("egor/blog", "-x", "compose.yaml").is_err());
        assert!(Source::new("egor/blog", "a..b", "compose.yaml").is_err());
        assert!(Source::new("egor/blog", "main", "../etc/passwd").is_err());
        assert!(Source::new("egor/blog", "main", "/etc/passwd").is_err());
        assert!(Source::new("egor/blog", "main", "a?b").is_err());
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
