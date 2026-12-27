//! Reads a repository on this machine through the stand-in for `git`, which is the real program
//! kept away from the network.

use std::path::{Path, PathBuf};
use std::process::Command;

use hub_ops::git::{Address, Contents, Git, GitError};

struct Repositories {
    folder: PathBuf,
    git: Git,
}

impl Repositories {
    fn new() -> Self {
        let folder = std::env::temp_dir().join(format!("rizzy-git-{}", hub_ops::hex(6)));
        std::fs::create_dir_all(folder.join("repositories/me/blog")).unwrap();
        let stand_in = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/git");
        std::os::unix::fs::symlink(stand_in, folder.join("git")).unwrap();
        let this = Self {
            git: Git::through(folder.join("git")),
            folder,
        };
        this.git(&["init", "--quiet", "--initial-branch=main"]);
        this.git(&["config", "uploadpack.allowFilter", "true"]);

        this
    }

    fn git(&self, args: &[&str]) -> String {
        let output = Command::new("git")
            .current_dir(self.folder.join("repositories/me/blog"))
            .args(["-c", "user.name=Me", "-c", "user.email=me@example.test"])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env_remove("GIT_DIR")
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");

        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn commit(&self, files: &[(&str, &str)]) -> String {
        for (path, text) in files {
            let path = self.folder.join("repositories/me/blog").join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        self.git(&["add", "."]);
        self.git(&["commit", "--quiet", "--message", "Change"]);

        self.git(&["rev-parse", "HEAD"])
    }

    fn calls(&self) -> String {
        std::fs::read_to_string(self.folder.join("git-calls")).unwrap()
    }
}

impl Drop for Repositories {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn blog() -> Address {
    Address::parse("https://git.example.test/me/blog").unwrap()
}

#[tokio::test]
async fn a_repository_is_read_at_the_newest_commit_of_a_branch() {
    let remote = Repositories::new();
    let first = remote.commit(&[("compose.yaml", "services: {}\n"), ("web/Dockerfile", "FROM alpine\n")]);
    remote.git(&["branch", "feature/x"]);

    let branches = remote.git.branches(&blog()).await.unwrap();
    assert_eq!(branches.default.as_deref(), Some("main"));
    assert_eq!(branches.all, ["feature/x", "main"]);

    let fetched = remote
        .git
        .fetch_branch(&blog(), "main", &remote.folder.join("a"), Contents::Names)
        .await
        .unwrap();
    assert_eq!(fetched.commit, first);
    let paths: Vec<String> = fetched
        .entries()
        .await
        .unwrap()
        .into_iter()
        .map(|entry| entry.path)
        .collect();
    assert_eq!(paths, ["compose.yaml", "web/Dockerfile"]);
    let compose = fetched.file("compose.yaml", 100).await.unwrap();
    assert_eq!(compose.as_deref(), Some(b"services: {}\n".as_slice()));
    assert_eq!(fetched.file("nope.yaml", 100).await.unwrap(), None);
    assert_eq!(fetched.file("web", 100).await.unwrap(), None);
    assert!(matches!(
        fetched.file("compose.yaml", 5).await,
        Err(GitError::TooLarge(path)) if path == "compose.yaml"
    ));

    assert!(matches!(
        remote.git.fetch_branch(&blog(), "nope", &remote.folder.join("b"), Contents::Names).await,
        Err(GitError::NoBranch(name)) if name == "nope"
    ));
    assert!(remote.calls().lines().all(|call| call.contains("credential.helper=")));
}

#[tokio::test]
async fn an_older_commit_is_archived_after_the_branch_moved_on() {
    let remote = Repositories::new();
    let first = remote.commit(&[("hello.txt", "one\n")]);
    remote.commit(&[("hello.txt", "two\n")]);

    let fetched = remote
        .git
        .fetch_commit(&blog(), &first, "main", &remote.folder.join("a"), Contents::All)
        .await
        .unwrap();
    let archive = remote.folder.join("source.tar.gz");
    let size = fetched.archive(&archive).await.unwrap();

    assert_eq!(size, std::fs::metadata(&archive).unwrap().len());
    let mut files = tar::Archive::new(flate2::read::GzDecoder::new(std::fs::File::open(&archive).unwrap()));
    let hello = files
        .entries()
        .unwrap()
        .map(Result::unwrap)
        .find(|entry| entry.path().unwrap() == Path::new("source/hello.txt"))
        .unwrap();
    assert_eq!(std::io::read_to_string(hello).unwrap(), "one\n");

    let gone = "1".repeat(40);
    assert!(matches!(
        remote
            .git
            .fetch_commit(&blog(), &gone, "main", &remote.folder.join("b"), Contents::All)
            .await,
        Err(GitError::NoCommit(_))
    ));
}

#[tokio::test]
async fn a_host_that_does_not_answer_is_named() {
    let folder = std::env::temp_dir().join(format!("rizzy-git-{}", hub_ops::hex(6)));
    let nowhere = Address::parse("http://127.0.0.1:1/me/blog").unwrap();

    let refused = Git::through("git")
        .fetch_branch(&nowhere, "main", &folder, Contents::Names)
        .await;

    let _ = std::fs::remove_dir_all(&folder);
    assert!(refused.unwrap_err().to_string().contains("127.0.0.1"));
}
