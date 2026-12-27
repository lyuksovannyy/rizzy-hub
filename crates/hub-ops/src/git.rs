//! Reads repositories by their address with the `git` program, without an account: branches, the
//! files at a commit and an archive to build images from. Accounts go through their provider's API.
//!
//! What it fetches is somebody else's: nothing is checked out, no hook or submodule runs, and
//! only http and https are spoken.

use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;

pub type Result<T> = std::result::Result<T, GitError>;

const TIMEOUT: Duration = Duration::from_secs(2 * 60);
const MAX_REPOSITORY: u64 = 512 * 1024 * 1024;
const MAX_LISTING: usize = 32 * 1024 * 1024;
const MAX_COMPLAINT: u64 = 64 * 1024;
/// How often the size of what is being fetched is looked at.
const SIZE_POLL: Duration = Duration::from_millis(500);

/// Variables that would point git at another repository, or have somebody asked for a password.
const FOREIGN: [&str; 9] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
    "GIT_ASKPASS",
    "SSH_ASKPASS",
];

#[derive(Debug, Error)]
pub enum GitError {
    #[error("{0} asks for a login: the repository is private, or there is none at that address.")]
    Login(String),
    #[error("There is no repository at that address on {0}.")]
    NoRepository(String),
    #[error("The repository has no branch {0}.")]
    NoBranch(String),
    #[error("The repository no longer has the commit {0}.")]
    NoCommit(String),
    #[error("{0} is too large to read here.")]
    TooLarge(String),
    #[error("{0} took longer than 2 minutes to answer.")]
    TimedOut(String),
    #[error("Couldn't read the repository: {0}")]
    Failed(String),
}

/// The web address of a repository, `https://github.com/me/blog`, without a login in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address(String);

impl Address {
    pub fn parse(text: &str) -> std::result::Result<Self, &'static str> {
        let text = text.trim().trim_end_matches('/');
        let Some(rest) = text.strip_prefix("https://").or_else(|| text.strip_prefix("http://")) else {
            return Err("Use the repository's https:// or http:// address, like https://github.com/me/blog.");
        };
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));

        if host.contains('@') {
            return Err("Leave the login out of the address. A private repository needs a connected account.");
        }
        if text.len() > 500 || text.contains(|c: char| c.is_whitespace() || c.is_control() || "?#\\\"'<>".contains(c)) {
            return Err("Use the bare address of the repository, like https://github.com/me/blog.");
        }
        if host.is_empty() || host.starts_with([':', '-', '.']) || path.is_empty() {
            return Err("That address names no repository. Copy the whole one, like https://github.com/me/blog.");
        }

        Ok(Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn host(&self) -> &str {
        let rest = self.0.split_once("://").map_or("", |(_, rest)| rest);

        rest.split('/').next().unwrap_or_default()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Branches {
    /// The branch the repository opens with.
    pub default: Option<String>,
    pub all: Vec<String>,
}

/// What a repository has at a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub kind: EntryKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Symlink,
    /// Also a submodule, which is an empty folder in an archive.
    Folder,
}

impl EntryKind {
    /// By the mode git keeps: `100644`, `120000`, `040000`, `160000`.
    pub fn of(mode: &str) -> Self {
        match mode {
            "120000" => Self::Symlink,
            mode if mode.starts_with("100") => Self::File,
            _ => Self::Folder,
        }
    }
}

/// The `git` program of the hub's own machine.
#[derive(Debug, Clone)]
pub struct Git {
    program: PathBuf,
}

/// What a fetch brings along.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Contents {
    /// The names; a file follows when it is read, if the server can do that.
    Names,
    All,
}

/// One commit of a repository, fetched into a folder of its own.
#[derive(Debug)]
pub struct Fetched {
    git: Git,
    address: Address,
    folder: PathBuf,
    pub commit: String,
}

impl Git {
    pub fn through(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
        }
    }

    pub async fn branches(&self, address: &Address) -> Result<Branches> {
        let url = address.as_str();
        let head = self.ask(address, &["ls-remote", "--symref", "--", url, "HEAD"]).await?;
        let heads = self.ask(address, &["ls-remote", "--heads", "--", url]).await?;

        Ok(Branches {
            default: head.lines().find_map(|line| {
                let name = line.strip_prefix("ref: refs/heads/")?;
                Some(name.split_once('\t')?.0.to_owned())
            }),
            all: heads
                .lines()
                .filter_map(|line| Some(line.split_once("\trefs/heads/")?.1.to_owned()))
                .collect(),
        })
    }

    /// The newest commit of `branch`, into `folder`, which must not exist yet.
    pub async fn fetch_branch(
        &self,
        address: &Address,
        branch: &str,
        folder: &Path,
        contents: Contents,
    ) -> Result<Fetched> {
        self.prepare(address, folder).await?;
        self.fetch(address, folder, &format!("refs/heads/{branch}"), contents)
            .await
            .map_err(|error| match error {
                GitError::Failed(reason) if reason.contains("couldn't find remote ref") => {
                    GitError::NoBranch(branch.to_owned())
                }
                error => error,
            })?;

        self.fetched(address, folder).await
    }

    /// `commit`, even after `branch` moved on.
    pub async fn fetch_commit(
        &self,
        address: &Address,
        commit: &str,
        branch: &str,
        folder: &Path,
        contents: Contents,
    ) -> Result<Fetched> {
        if !is_commit(commit) {
            return Err(GitError::NoCommit(commit.to_owned()));
        }
        self.prepare(address, folder).await?;
        match self.fetch(address, folder, commit, contents).await {
            Ok(()) => {}
            // Some servers hand out branches only...
            Err(GitError::Failed(_)) => {
                self.fetch(address, folder, &format!("refs/heads/{branch}"), contents)
                    .await?;
            }
            Err(error) => return Err(error),
        }
        let fetched = self.fetched(address, folder).await?;
        if fetched.commit != commit {
            return Err(GitError::NoCommit(commit.get(..12).unwrap_or(commit).to_owned()));
        }

        Ok(fetched)
    }

    async fn prepare(&self, address: &Address, folder: &Path) -> Result<()> {
        let path = folder.to_string_lossy();
        self.ask(
            address,
            &["init", "--bare", "--quiet", "--template=", "--", path.as_ref()],
        )
        .await?;
        self.ask_in(folder, address, &["config", "remote.origin.url", address.as_str()])
            .await?;

        Ok(())
    }

    async fn fetch(&self, address: &Address, folder: &Path, what: &str, contents: Contents) -> Result<()> {
        let refspec = format!("+{what}:refs/heads/fetched");
        let mut args = vec![
            "fetch",
            "--quiet",
            "--depth=1",
            "--no-tags",
            "--no-recurse-submodules",
            "--no-write-fetch-head",
        ];
        if contents == Contents::Names {
            args.push("--filter=blob:none");
        }
        args.extend(["origin", &refspec]);
        self.ask_in(folder, address, &args).await?;

        Ok(())
    }

    async fn fetched(&self, address: &Address, folder: &Path) -> Result<Fetched> {
        let commit = self
            .ask_in(
                folder,
                address,
                &["rev-parse", "--verify", "refs/heads/fetched^{commit}"],
            )
            .await?;

        Ok(Fetched {
            git: self.clone(),
            address: address.clone(),
            folder: folder.to_owned(),
            commit: commit.trim().to_owned(),
        })
    }

    async fn ask(&self, address: &Address, args: &[&str]) -> Result<String> {
        self.text(None, address, args).await
    }

    async fn ask_in(&self, folder: &Path, address: &Address, args: &[&str]) -> Result<String> {
        self.text(Some(folder), address, args).await
    }

    async fn text(&self, folder: Option<&Path>, address: &Address, args: &[&str]) -> Result<String> {
        let output = self.run(folder, address, args, MAX_LISTING, "The repository").await?;

        Ok(String::from_utf8_lossy(&output).into_owned())
    }

    /// Runs git and returns what it printed, at most `limit` bytes of it. `folder` is also what
    /// may not grow past the size of a repository the hub reads.
    async fn run(
        &self,
        folder: Option<&Path>,
        address: &Address,
        args: &[&str],
        limit: usize,
        subject: &str,
    ) -> Result<Vec<u8>> {
        let mut command = self.command(folder, args);
        let mut child = command
            .spawn()
            .map_err(|error| GitError::Failed(format!("could not run {}: {error}", self.program.display())))?;
        let stdout = child.stdout.take().expect("stdout is piped");
        let stderr = child.stderr.take().expect("stderr is piped");

        let answer = async {
            let mut printed = Vec::new();
            let mut stdout = stdout.take(limit as u64 + 1);
            let (read, complaint) = tokio::join!(stdout.read_to_end(&mut printed), complaint(stderr));
            read.map_err(|error| GitError::Failed(error.to_string()))?;
            if printed.len() > limit {
                return Err(GitError::TooLarge(subject.to_owned()));
            }
            let status = child
                .wait()
                .await
                .map_err(|error| GitError::Failed(error.to_string()))?;

            Ok((printed, status, complaint))
        };
        // Dropping the child, as every early end here does, kills it.
        let (printed, status, complaint): (Vec<u8>, ExitStatus, String) = tokio::select! {
            answer = answer => answer?,
            () = outgrown(folder) => return Err(GitError::TooLarge("The repository".to_owned())),
            () = tokio::time::sleep(TIMEOUT) => return Err(GitError::TimedOut(address.host().to_owned())),
        };
        if !status.success() {
            return Err(refused(&complaint, address));
        }

        Ok(printed)
    }

    fn command(&self, folder: Option<&Path>, args: &[&str]) -> Command {
        let mut command = Command::new(&self.program);
        for name in FOREIGN {
            command.env_remove(name);
        }
        command
            .env("GIT_ALLOW_PROTOCOL", "http:https")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("LC_ALL", "C");
        if let Some(folder) = folder {
            command.arg("--git-dir").arg(folder);
        }
        command
            .args(["-c", "credential.helper=", "-c", "gc.auto=0"])
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        command
    }
}

impl Fetched {
    /// Every file, symlink and submodule. Folders show only in the paths.
    pub async fn entries(&self) -> Result<Vec<Entry>> {
        let listing = self
            .git
            .ask_in(&self.folder, &self.address, &["ls-tree", "-r", "-z", &self.commit])
            .await?;

        Ok(listing.split('\0').filter_map(listed).collect())
    }

    /// The file at `path`, or `None` where there is none. More than `limit` bytes are refused.
    pub async fn file(&self, path: &str, limit: usize) -> Result<Option<Vec<u8>>> {
        let object = format!("{}:{path}", self.commit);
        let read = self
            .git
            .run(
                Some(&self.folder),
                &self.address,
                &["cat-file", "blob", &object],
                limit,
                path,
            )
            .await;

        match read {
            Ok(bytes) => Ok(Some(bytes)),
            Err(GitError::Failed(reason))
                // The last is a folder...
                if ["does not exist in", "Not a valid object name", "bad file"]
                    .iter()
                    .any(|sign| reason.contains(sign)) =>
            {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    /// Writes the files as a gzipped tar with one top folder, as GitHub's and Forgejo's have.
    pub async fn archive(&self, to: &Path) -> Result<u64> {
        let output = format!("--output={}", to.display());
        self.git
            .ask_in(
                &self.folder,
                &self.address,
                &["archive", "--format=tar.gz", "--prefix=source/", &output, &self.commit],
            )
            .await?;
        let written = tokio::fs::metadata(to)
            .await
            .map_err(|error| GitError::Failed(error.to_string()))?;

        Ok(written.len())
    }
}

fn is_commit(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|c| c.is_ascii_hexdigit())
}

/// A line of `ls-tree`: `100644 blob <id>\t<path>`.
fn listed(line: &str) -> Option<Entry> {
    let (about, path) = line.split_once('\t')?;

    Some(Entry {
        path: path.to_owned(),
        kind: EntryKind::of(about.split(' ').next()?),
    })
}

/// Ends once `folder` holds more than a repository may.
async fn outgrown(folder: Option<&Path>) {
    let Some(folder) = folder.map(Path::to_owned) else {
        return std::future::pending().await;
    };
    loop {
        tokio::time::sleep(SIZE_POLL).await;
        let folder = folder.clone();
        let size = tokio::task::spawn_blocking(move || size_of(&folder)).await;
        if size.is_ok_and(|size| size > MAX_REPOSITORY) {
            return;
        }
    }
}

fn size_of(folder: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return 0;
    };

    entries
        .flatten()
        .map(|entry| match entry.metadata() {
            Ok(about) if about.is_dir() => size_of(&entry.path()),
            Ok(about) => about.len(),
            Err(_) => 0,
        })
        .sum()
}

async fn complaint(mut stderr: impl AsyncRead + Unpin) -> String {
    let mut text = Vec::new();
    let _ = (&mut stderr).take(MAX_COMPLAINT).read_to_end(&mut text).await;
    // Read to its end, or git would stop at a full pipe...
    let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;

    String::from_utf8_lossy(&text).into_owned()
}

fn refused(complaint: &str, address: &Address) -> GitError {
    let host = address.host().to_owned();
    if complaint.contains("could not read Username") || complaint.contains("Authentication failed") {
        return GitError::Login(host);
    }
    if complaint.contains("not found") && complaint.contains("repository '") {
        return GitError::NoRepository(host);
    }
    let reason = complaint
        .lines()
        .rev()
        .find_map(|line| line.trim().strip_prefix("fatal: "))
        .unwrap_or(complaint.trim());

    GitError::Failed(reason.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_plain_web_addresses() {
        for good in [
            "https://github.com/me/blog",
            " https://github.com/me/blog.git/ ",
            "http://192.168.1.20:3000/me/blog",
            "https://gitlab.com/group/sub/blog",
        ] {
            assert!(Address::parse(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "github.com/me/blog",
            "file:///etc",
            "ssh://git@github.com/me/blog",
            "git@github.com:me/blog.git",
            "ext::sh -c id",
            "--upload-pack=id",
            "https://me:secret@github.com/me/blog",
            "https://me@github.com/me/blog",
            "https://github.com",
            "https:///me/blog",
            "https://github.com/me/blog?x=1",
            "https://github.com/me/blog#readme",
            "https://github.com/me/blog --upload-pack=id",
            "https://github.com/me/blog\nx",
        ] {
            assert!(Address::parse(bad).is_err(), "{bad}");
        }
        assert_eq!(
            Address::parse("http://192.168.1.20:3000/me/blog").unwrap().host(),
            "192.168.1.20:3000"
        );
    }

    #[test]
    fn refusals_are_told_in_words() {
        let address = Address::parse("https://github.com/me/blog").unwrap();
        let login = "fatal: could not read Username for 'https://github.com': terminal prompts disabled\n";
        assert!(matches!(refused(login, &address), GitError::Login(host) if host == "github.com"));
        let gone = "fatal: repository 'https://github.com/me/blog/' not found\n";
        assert!(matches!(refused(gone, &address), GitError::NoRepository(_)));
        let dns = "warning: x\nfatal: unable to access 'https://a/': Could not resolve host: a\n";
        assert_eq!(
            refused(dns, &address).to_string(),
            "Couldn't read the repository: unable to access 'https://a/': Could not resolve host: a"
        );
    }

    #[test]
    fn a_listing_tells_files_from_symlinks_and_submodules() {
        for (line, path, kind) in [
            ("100644 blob 1f\tdeploy/a b.yaml", "deploy/a b.yaml", EntryKind::File),
            ("100755 blob 1f\trun.sh", "run.sh", EntryKind::File),
            ("120000 blob 1f\tlink", "link", EntryKind::Symlink),
            ("160000 commit 1f\tmodule", "module", EntryKind::Folder),
        ] {
            let path = path.to_owned();
            assert_eq!(listed(line), Some(Entry { path, kind }));
        }
        assert_eq!(listed(""), None);
    }
}
