//! The files of a volume, whether or not a container runs on it. Every request starts a helper
//! container of its own on the volume, runs one fixed script in it and lets it go again.
//!
//! A path a person typed reaches a script as an argument, never as part of its text. The scripts
//! follow links only as far as they stay inside the volume.

use std::collections::HashSet;
use std::fs::File;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use serde::Serialize;
use thiserror::Error;
use tokio::io::AsyncReadExt;
use tokio::process::{Child, ChildStdout};
use tokio::task::JoinHandle;

use crate::archive::HELPER_IMAGE;
use crate::containers::{Action, check_name};
use crate::inventory::{self, parse_volumes};
use crate::labels::{FILES_HELPER, HELPER_LABEL, WORK_HELPER, helper_name};
use crate::{Containers, OpsError, Runtime};

const TIMEOUT: Duration = Duration::from_secs(60);
/// Deleting a folder with a million files, or taking in a large upload over a slow link.
const LONG: Duration = Duration::from_secs(60 * 60);

/// Entries of one folder that are listed. More are said to be there.
pub const MOST_ENTRIES: usize = 5000;

const LONGEST_PATH: usize = 4096;
const LONGEST_NAME: usize = 255;

/// How much of what a helper complains about is kept.
const MOST_COMPLAINTS: usize = 16 * 1024;

const CHUNK: usize = 64 * 1024;

/// What a file is written into before it takes its name, beside the place it goes to.
const PART: &str = ".rizzy-part-";

/// The exit codes the scripts answer with. The engines keep 125 to 127 for themselves, and what a
/// signal ended is above 128.
const MISSING: i32 = 40;
const OUTSIDE: i32 = 41;
const NOT_A_FOLDER: i32 = 42;
const NOT_A_FILE: i32 = 43;
const TAKEN: i32 = 44;
const CHANGED: i32 = 45;
const TOO_LARGE: i32 = 46;
const CUT_OFF: i32 = 47;
const NOT_EMPTY: i32 = 48;

/// What a helper answers when `rm --force` ended it: 128 and SIGKILL.
const KILLED: i32 = 137;

/// Every script starts with this. `real` leaves in `$r` where a path leads once its links are
/// followed. The `x` keeps a line break at the end of a name, which `$(…)` would drop.
const REAL: &str = r#"set -u
real() {
    r=$(realpath -e -- "$1" 2>/dev/null && printf x) || exit 40
    r=${r%?x}
    case "$r" in /volume | /volume/*) ;; *) exit 41 ;; esac
}
"#;

/// `$1` the folder, `$2` how many entries. After them, an empty field, the names of the links among
/// them, another one, and for each link `i` or `o`: whether it stays in the volume. What `%Y` finds
/// for one that leads out is a file of the helper's own image.
const LIST: &str = r#"real "/volume/$1"
[ -d "$r" ] || exit 42
cd -P -- "$r" || exit 1
TZ=UTC0 find . -mindepth 1 -maxdepth 1 \
    -printf '%y\0%s\0%TY-%Tm-%TdT%TH:%TM:%TS\0%m\0%U\0%G\0%Y\0%f\0%l\0' | head -z -n "$(($2 * 9))"
find . -mindepth 1 -maxdepth 1 -type l -printf '%f\0' | head -z -n "$2" >/tmp/copy || exit 1
printf '\0'
cat /tmp/copy
printf '\0'
sed -z 's|^|./|' /tmp/copy | xargs -0 -r realpath -mz -- |
    LC_ALL=C sed -z 's|^/volume\(/.*\)\{0,1\}$|i|; t; s|.*|o|'
"#;

/// `$1` the file, `$2` the most bytes. Prints its checksum on a line, then the file. Both are of
/// one copy, so they belong together whatever writes to the file meanwhile.
const READ: &str = r#"real "/volume/$1"
[ -f "$r" ] || exit 43
head -c "$(($2 + 1))" -- "$r" >/tmp/copy || exit 1
[ "$(stat -c %s /tmp/copy)" -le "$2" ] || exit 46
sha256sum </tmp/copy | cut -c1-64
cat /tmp/copy
"#;

/// `$1` the folder, `$2` the name, `$3` the size, `$4` `new`, `replace` or the checksum of the
/// file it was made from. The bytes come on stdin and take the file's place once all of them are
/// there, with its owner and mode; a new file belongs to whoever has the folder.
const WRITE: &str = r#"real "/volume/$1"
[ -d "$r" ] || exit 42
folder=$r
target="$folder/$2"
exists=
if [ -e "$target" ] || [ -L "$target" ]; then
    [ "$4" != new ] || exit 44
    real "$target"
    target=$r
    [ -f "$target" ] || exit 43
    folder=${target%/*}
    exists=1
elif [ "$4" != new ] && [ "$4" != replace ]; then
    exit 40
fi
find "$folder" -maxdepth 1 -type f -name '.rizzy-part-*' -mmin +720 -delete 2>/dev/null
part=$(mktemp -- "$folder/.rizzy-part-XXXXXXXXXX") || exit 1
trap 'rm -f -- "$part"' EXIT
trap 'exit 1' HUP INT TERM
cat >"$part" || exit 1
[ "$(stat -c %s -- "$part")" = "$3" ] || exit 47
sum=$(sha256sum <"$part" | cut -c1-64)
if [ -n "$exists" ]; then
    if [ "$4" != replace ]; then
        [ "$(sha256sum <"$target" | cut -c1-64)" = "$4" ] || exit 45
    fi
    chown --reference="$target" -- "$part" && chmod --reference="$target" -- "$part" || exit 1
    mv -fT -- "$part" "$target" || exit 1
else
    chown --reference="$folder" -- "$part" && chmod 644 -- "$part" || exit 1
    mv -nT -- "$part" "$target" 2>/dev/null
    [ ! -e "$part" ] || exit 44
fi
echo "$sum"
"#;

/// `$1` the folder it goes into, `$2` its name.
const MAKE_FOLDER: &str = r#"real "/volume/$1"
[ -d "$r" ] || exit 42
target="$r/$2"
if [ -e "$target" ] || [ -L "$target" ]; then exit 44; fi
mkdir -- "$target" && chown --reference="$r" -- "$target" && chmod 755 -- "$target" || exit 1
"#;

/// `$1` the folder, `$2` the name in it, `$3` the new name. A link is renamed, not followed.
const RENAME: &str = r#"real "/volume/$1"
cd -P -- "$r" 2>/dev/null || exit 42
[ -e "./$2" ] || [ -L "./$2" ] || exit 40
if [ -e "./$3" ] || [ -L "./$3" ]; then exit 44; fi
mv -nT -- "./$2" "./$3" || exit 1
"#;

/// `$1` the folder, `$2` the name in it, `$3` `all` for a folder with everything in it. A link is
/// deleted, not what it leads to.
const DELETE: &str = r#"real "/volume/$1"
cd -P -- "$r" 2>/dev/null || exit 42
[ -e "./$2" ] || [ -L "./$2" ] || exit 40
if [ -d "./$2" ] && [ ! -L "./$2" ]; then
    if [ "$3" = all ]; then
        rm -rf --one-file-system -- "./$2" || exit 1
    else
        rmdir -- "./$2" 2>/dev/null || exit 48
    fi
else
    rm -f -- "./$2" || exit 1
fi
"#;

/// `$1` a file or folder. Prints `file` and its size, or `folder`, on a line, then the file as it
/// is, or a tar of the folder. A file that grows meanwhile ends where it ended at the start, and
/// tar's 1 only says that files changed under it.
const DOWNLOAD: &str = r#"real "/volume/$1"
if [ -f "$r" ]; then
    size=$(stat -c %s -- "$r") || exit 1
    echo "file $size"
    exec head -c "$size" -- "$r"
fi
[ -d "$r" ] || exit 43
echo folder
if [ "$r" = /volume ]; then
    tar --create --numeric-owner --file=- --directory=/volume .
else
    tar --create --numeric-owner --file=- --directory="${r%/*}" -- "./${r##*/}"
fi
code=$?
[ "$code" -le 1 ] || exit "$code"
"#;

/// Why something could not be done with a volume's files.
#[derive(Debug, Error)]
pub enum FileError {
    #[error("There is no such volume.")]
    NoVolume,
    /// The machine doesn't have the helper's image; see `Containers::ensure_helper`.
    #[error("The helper image is not on the machine.")]
    NoHelper,
    /// Somebody ended the helper: the hub, before it copies or switches the volume.
    #[error("It was stopped before it was done.")]
    Ended,
    #[error("{0}")]
    BadPath(&'static str),
    #[error("It is not there any more.")]
    Missing,
    #[error("It leads out of the volume.")]
    Outside,
    #[error("It is not a folder.")]
    NotAFolder,
    #[error("It is not a file.")]
    NotAFile,
    #[error("Something with this name is there already.")]
    Taken,
    #[error("The file was changed since you opened it.")]
    Changed,
    #[error("The file is too large.")]
    TooLarge,
    #[error("Not all of it arrived.")]
    CutOff,
    #[error("The folder is not empty.")]
    NotEmpty,
    #[error(transparent)]
    Engine(#[from] OpsError),
}

impl From<std::io::Error> for FileError {
    fn from(error: std::io::Error) -> Self {
        Self::Engine(error.into())
    }
}

type Result<T> = std::result::Result<T, FileError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Folder,
    File,
    Link,
    /// A socket, a pipe or a device.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    pub name: String,
    pub kind: Kind,
    pub size: u64,
    /// In UTC, to the second.
    pub modified: String,
    /// Octal, such as `644`.
    pub mode: String,
    pub uid: String,
    pub gid: String,
    /// What a link says it leads to.
    pub target: Option<String>,
    /// What is there, if anything is.
    pub leads_to: Option<Kind>,
    /// A link that leads out of the volume, where only the app's own container sees what is there.
    pub outside: bool,
    /// False when its name isn't UTF-8: `name` is then only like it, and nothing can be done with it.
    pub reachable: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listing {
    pub entries: Vec<Entry>,
    /// There are more than `MOST_ENTRIES`.
    pub truncated: bool,
}

/// A small file with the checksum `write_file` wants back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contents {
    pub bytes: Vec<u8>,
    pub checksum: String,
}

/// What may be at the place an upload goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Existing {
    Refuse,
    Replace,
}

/// What a helper reads on its stdin.
pub(crate) enum Input<'a> {
    Nothing,
    Bytes(&'a [u8]),
    File(File),
}

impl Containers {
    /// The volume of exactly this name. Podman's `inspect` also answers to the start of one.
    pub async fn volume(&self, name: &str) -> crate::Result<Option<inventory::Volume>> {
        check_name(name)?;
        match self.run(&["volume", "inspect", name]).await {
            Ok(json) => Ok(parse_volumes(&json, self.runtime().program())?
                .into_iter()
                .find(|volume| volume.name == name)),
            Err(OpsError::Failed { stderr, .. }) if self.runtime().no_such_volume(&stderr) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// What is in a folder of the volume, in no order. The root is the empty path.
    pub async fn list_files(&self, volume: &str, path: &str) -> Result<Listing> {
        let path = checked(path)?;
        let most = (MOST_ENTRIES + 1).to_string();
        let printed = self
            .help(volume, false, LIST, &[path, &most], Input::Nothing, TIMEOUT)
            .await?;

        Ok(listing(&printed))
    }

    /// A file of at most `limit` bytes.
    pub async fn read_file(&self, volume: &str, path: &str, limit: usize) -> Result<Contents> {
        let path = checked(path)?;
        let limit = limit.to_string();
        let mut printed = self
            .help(volume, false, READ, &[path, &limit], Input::Nothing, TIMEOUT)
            .await?;
        let end = printed
            .iter()
            .position(|byte| *byte == b'\n')
            .ok_or(FileError::CutOff)?;
        let bytes = printed.split_off(end + 1);

        Ok(Contents {
            bytes,
            checksum: String::from_utf8_lossy(&printed).trim().to_owned(),
        })
    }

    /// Puts `bytes` in the place of a file that still has the checksum it was read with, and
    /// returns the new one.
    pub async fn write_file(&self, volume: &str, path: &str, bytes: &[u8], expected: &str) -> Result<String> {
        if expected.len() != 64 || !expected.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(FileError::Changed);
        }
        let size = bytes.len().to_string();
        let (folder, name) = split(path)?;
        let printed = self
            .help(
                volume,
                true,
                WRITE,
                &[folder, name, &size, expected],
                Input::Bytes(bytes),
                TIMEOUT,
            )
            .await?;

        Ok(String::from_utf8_lossy(&printed).trim().to_owned())
    }

    /// An empty file.
    pub async fn make_file(&self, volume: &str, path: &str) -> Result<()> {
        let (folder, name) = split(path)?;

        self.help(
            volume,
            true,
            WRITE,
            &[folder, name, "0", "new"],
            Input::Nothing,
            TIMEOUT,
        )
        .await
        .map(drop)
    }

    pub async fn make_folder(&self, volume: &str, path: &str) -> Result<()> {
        let (folder, name) = split(path)?;

        self.help(volume, true, MAKE_FOLDER, &[folder, name], Input::Nothing, TIMEOUT)
            .await
            .map(drop)
    }

    /// Copies a file of this machine into the volume.
    pub async fn upload_file(&self, volume: &str, path: &str, from: &Path, existing: Existing) -> Result<()> {
        let (folder, name) = split(path)?;
        let file = File::open(from)?;
        let size = file.metadata()?.len().to_string();
        let existing = match existing {
            Existing::Refuse => "new",
            Existing::Replace => "replace",
        };

        self.help(
            volume,
            true,
            WRITE,
            &[folder, name, &size, existing],
            Input::File(file),
            LONG,
        )
        .await
        .map(drop)
    }

    /// Gives what is at `path` another name in the same folder.
    pub async fn rename_file(&self, volume: &str, path: &str, name: &str) -> Result<()> {
        let (folder, from) = split(path)?;
        check_file_name(name)?;

        self.help(volume, true, RENAME, &[folder, from, name], Input::Nothing, TIMEOUT)
            .await
            .map(drop)
    }

    /// Deletes a file, a link or an empty folder, and only when told so a folder with `everything`
    /// in it.
    pub async fn delete_file(&self, volume: &str, path: &str, everything: bool) -> Result<()> {
        let (folder, name) = split(path)?;
        let how = if everything { "all" } else { "empty" };

        self.help(volume, true, DELETE, &[folder, name, how], Input::Nothing, LONG)
            .await
            .map(drop)
    }

    /// Starts sending a file, or a folder as a tar.
    pub async fn download_file(&self, volume: &str, path: &str) -> Result<Download> {
        let path = checked(path)?;
        let name = helper_name(FILES_HELPER);
        let args = helper(volume, false, &name, &[]);
        let script = format!("{REAL}{DOWNLOAD}");
        let mut args: Vec<&str> = args.iter().map(String::as_str).collect();
        args.extend(["-c", &script, "sh", path]);
        self.exists(volume).await?;

        let mut command = self.command(&args)?;
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|source| self.spawn_error(source))?;
        let stdout = child.stdout.take().expect("stdout is piped");
        let mut stderr = child.stderr.take().expect("stderr is piped");
        // Read to its end, or a tar with much to say would wait for a reader.
        let complaints = tokio::spawn(async move {
            let mut kept = Vec::new();
            let mut chunk = [0u8; 4096];
            while let Ok(read @ 1..) = stderr.read(&mut chunk).await {
                kept.extend_from_slice(&chunk[..read.min(MOST_COMPLAINTS.saturating_sub(kept.len()))]);
            }
            kept
        });
        let mut download = Download {
            containers: self.clone(),
            name,
            child,
            stdout,
            complaints,
            size: None,
        };

        match tokio::time::timeout(TIMEOUT, download.begin()).await {
            Ok(Ok(size)) => {
                download.size = size;
                Ok(download)
            }
            Ok(Err(error)) => {
                download.end().await;
                Err(error)
            }
            Err(_) => {
                download.end().await;
                Err(self.timed_out().into())
            }
        }
    }

    /// `run` would make a volume that isn't there.
    async fn exists(&self, volume: &str) -> Result<()> {
        self.volume(volume).await?.map(drop).ok_or(FileError::NoVolume)
    }

    /// Runs one of the scripts above in a helper on the volume and returns what it printed.
    async fn help(
        &self,
        volume: &str,
        writes: bool,
        script: &str,
        script_args: &[&str],
        input: Input<'_>,
        timeout: Duration,
    ) -> Result<Vec<u8>> {
        self.exists(volume).await?;
        let name = helper_name(FILES_HELPER);
        let args = helper(volume, writes, &name, &[]);
        self.script_in(&name, args, script, script_args, input, timeout).await
    }

    /// Runs one of the scripts of `archive` the same way, as the hub's own work.
    pub(crate) async fn work(
        &self,
        volume: &str,
        writes: bool,
        script: &str,
        input: Input<'_>,
        timeout: Duration,
    ) -> Result<Vec<u8>> {
        self.exists(volume).await?;
        let name = helper_name(WORK_HELPER);
        let args = helper(volume, writes, &name, &[]);
        self.script_in(&name, args, script, &[], input, timeout).await
    }

    async fn script_in(
        &self,
        name: &str,
        args: Vec<String>,
        script: &str,
        script_args: &[&str],
        input: Input<'_>,
        timeout: Duration,
    ) -> Result<Vec<u8>> {
        let script = format!("{REAL}{script}");
        let mut args: Vec<&str> = args.iter().map(String::as_str).collect();
        args.extend(["-c", &script, "sh"]);
        args.extend(script_args);

        let mut command = self.command(&args)?;
        let output = match input {
            Input::Nothing => self.fed(command, "", timeout).await,
            Input::Bytes(bytes) => self.fed(command, bytes, timeout).await,
            Input::File(file) => {
                command.stdin(file).stdout(Stdio::piped()).stderr(Stdio::piped());
                self.spawned_output(command, timeout).await
            }
        };
        let output = match output {
            Ok(output) => output,
            Err(error) => {
                // Its client is gone, which doesn't end the container.
                let _ = self.act(name, Action::Remove).await;
                return Err(error.into());
            }
        };

        match output.status.code() {
            Some(0) => Ok(output.stdout),
            code => Err(refusal(self.runtime(), code, &output.stderr)),
        }
    }

    fn timed_out(&self) -> OpsError {
        OpsError::TimedOut {
            program: self.program().into(),
        }
    }
}

/// A file or folder on its way out of a volume. Call `end` when done with it, whether or not all
/// of it was read: dropping it alone can leave the helper behind.
pub struct Download {
    containers: Containers,
    name: String,
    child: Child,
    stdout: ChildStdout,
    complaints: JoinHandle<Vec<u8>>,
    /// Of a file. A folder's tar has none before it is made.
    size: Option<u64>,
}

impl Download {
    pub fn size(&self) -> Option<u64> {
        self.size
    }

    pub fn is_folder(&self) -> bool {
        self.size.is_none()
    }

    /// Reads the line in front of the bytes, or finds out why there is none.
    async fn begin(&mut self) -> Result<Option<u64>> {
        let mut line = Vec::new();
        while line.len() < 64 {
            match self.stdout.read_u8().await {
                Ok(b'\n') => break,
                Ok(byte) => line.push(byte),
                Err(_) => return Err(self.failure().await.unwrap_or(FileError::CutOff)),
            }
        }
        let line = String::from_utf8_lossy(&line).into_owned();
        if line == "folder" {
            return Ok(None);
        }

        line.strip_prefix("file ")
            .and_then(|size| size.parse().ok())
            .map(Some)
            .ok_or_else(|| {
                FileError::Engine(OpsError::Parse {
                    program: self.containers.runtime().program().into(),
                    message: line,
                })
            })
    }

    /// The next bytes, or `None` once everything was sent.
    pub async fn read(&mut self) -> Result<Option<Vec<u8>>> {
        let mut chunk = vec![0; CHUNK];
        let read = self.stdout.read(&mut chunk).await?;
        if read > 0 {
            chunk.truncate(read);
            return Ok(Some(chunk));
        }

        match self.failure().await {
            Some(error) => Err(error),
            None => Ok(None),
        }
    }

    /// Why the helper failed, once it is through.
    async fn failure(&mut self) -> Option<FileError> {
        let status = match self.child.wait().await {
            Ok(status) if status.success() => return None,
            Ok(status) => status,
            Err(error) => return Some(error.into()),
        };
        let complaints = (&mut self.complaints).await.unwrap_or_default();

        Some(refusal(self.containers.runtime(), status.code(), &complaints))
    }

    /// Lets go of the helper, which may still be sending.
    pub async fn end(mut self) {
        if matches!(self.child.try_wait(), Ok(Some(_))) {
            return;
        }
        let _ = self.child.kill().await;
        let _ = self.containers.act(&self.name, Action::Remove).await;
    }
}

/// The start of a `run` for a helper on a volume, up to its image. Never with a label that would
/// make it part of a service: a deploy would take it for a leftover, a backup for something to stop.
pub(crate) fn helper(volume: &str, writes: bool, name: &str, options: &[&str]) -> Vec<String> {
    let mut args = helper_options(volume, writes, name, options);
    args.push(HELPER_IMAGE.into());

    args
}

/// `helper` without the image.
pub(crate) fn helper_options(volume: &str, writes: bool, name: &str, options: &[&str]) -> Vec<String> {
    let mut args: Vec<String> = [
        "run",
        "--rm",
        "--interactive",
        "--pull=never",
        "--network=none",
        // A shell takes no notice of SIGTERM, and Podman would wait ten seconds for it.
        "--stop-signal=SIGKILL",
    ]
    .iter()
    .chain(options)
    .map(|arg| (*arg).to_owned())
    .collect();
    args.extend([
        "--name".into(),
        name.into(),
        "--label".into(),
        format!("{HELPER_LABEL}={volume}"),
        "--volume".into(),
        format!("{volume}:/volume{}", if writes { "" } else { ":ro" }),
        "--workdir".into(),
        "/volume".into(),
        "--entrypoint".into(),
        "sh".into(),
    ]);

    args
}

fn refusal(runtime: Runtime, code: Option<i32>, stderr: &[u8]) -> FileError {
    let stderr = String::from_utf8_lossy(stderr).trim().to_owned();

    match code {
        Some(MISSING) => FileError::Missing,
        Some(OUTSIDE) => FileError::Outside,
        Some(NOT_A_FOLDER) => FileError::NotAFolder,
        Some(NOT_A_FILE) => FileError::NotAFile,
        Some(TAKEN) => FileError::Taken,
        Some(CHANGED) => FileError::Changed,
        Some(TOO_LARGE) => FileError::TooLarge,
        Some(CUT_OFF) => FileError::CutOff,
        Some(NOT_EMPTY) => FileError::NotEmpty,
        Some(KILLED) => FileError::Ended,
        _ if runtime.no_such_image(&stderr) => FileError::NoHelper,
        _ => FileError::Engine(OpsError::Failed {
            program: runtime.program().into(),
            stderr,
        }),
    }
}

/// A path inside a volume as it may be typed: relative, without steps up. Empty is the volume.
pub fn checked(path: &str) -> Result<&str> {
    if path.is_empty() {
        return Ok(path);
    }
    if path.len() > LONGEST_PATH {
        return Err(FileError::BadPath("The path is too long."));
    }
    if path.starts_with('/') {
        return Err(FileError::BadPath(
            "Type a path inside the volume, without a slash in front.",
        ));
    }
    for name in path.split('/') {
        check_file_name(name)?;
    }

    Ok(path)
}

/// The folder and the name in it. The volume itself has neither.
fn split(path: &str) -> Result<(&str, &str)> {
    if checked(path)?.is_empty() {
        return Err(FileError::BadPath("That is the volume itself."));
    }

    Ok(path.rsplit_once('/').unwrap_or(("", path)))
}

/// One name of a path.
pub fn check_file_name(name: &str) -> Result<()> {
    let reason = match name {
        "" => "A name can't be empty.",
        "." | ".." => "A path can't hold . or .. as a name.",
        _ if name.contains('/') => "A name can't hold a slash.",
        _ if name.contains('\0') => "A name can't hold a NUL byte.",
        _ if name.len() > LONGEST_NAME => "The name is too long.",
        _ if name.starts_with(PART) => "The hub uses names like this one for files on their way.",
        _ => return Ok(()),
    };

    Err(FileError::BadPath(reason))
}

fn listing(printed: &[u8]) -> Listing {
    let fields: Vec<&[u8]> = printed.split(|byte| *byte == 0).collect();
    // Only the first of an entry's fields is never empty, so the entries end at one that is.
    let entries = fields.chunks(9).take_while(|entry| !entry[0].is_empty()).count() * 9;
    let (entries, links) = fields.split_at(entries.min(fields.len()));
    let mut links = links.iter().skip(1).copied();
    let names: Vec<&[u8]> = links.by_ref().take_while(|name| !name.is_empty()).collect();
    let outside: HashSet<&[u8]> = names
        .into_iter()
        .zip(links)
        .filter_map(|(name, stays)| (stays == b"o").then_some(name))
        .collect();
    let mut entries: Vec<Entry> = entries
        .as_chunks::<9>()
        .0
        .iter()
        .map(|fields| {
            let text = |n: usize| String::from_utf8_lossy(fields[n]).into_owned();
            let kind = kind(fields[0]).unwrap_or(Kind::Other);
            let is_link = kind == Kind::Link;
            let outside = is_link && outside.contains(fields[7]);

            Entry {
                kind,
                size: text(1).parse().unwrap_or_default(),
                modified: format!("{}Z", text(2).split('.').next().unwrap_or_default()),
                mode: text(3),
                uid: text(4),
                gid: text(5),
                leads_to: if is_link && !outside {
                    self::kind(fields[6])
                } else {
                    None
                },
                outside,
                reachable: std::str::from_utf8(fields[7]).is_ok(),
                name: text(7),
                target: is_link.then(|| text(8)),
            }
        })
        .collect();
    let truncated = entries.len() > MOST_ENTRIES;
    entries.truncate(MOST_ENTRIES);
    entries.retain(|entry| !entry.name.starts_with(PART));

    Listing { entries, truncated }
}

/// `find`'s letter for what something is. `N`, `L` and `?` stand for a link that leads nowhere.
fn kind(letter: &[u8]) -> Option<Kind> {
    match letter {
        b"d" => Some(Kind::Folder),
        b"f" => Some(Kind::File),
        b"l" => Some(Kind::Link),
        b"N" | b"L" | b"?" => None,
        _ => Some(Kind::Other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_stays_inside_the_volume() {
        for path in ["", "conf", "conf/app.ini", "a b/ü", "line\nbreak", "..data", "-rf"] {
            assert_eq!(checked(path).unwrap(), path);
        }
        for path in [
            "/etc/passwd",
            "..",
            "../x",
            "conf/../../x",
            "conf//x",
            "conf/",
            "./x",
            "a\0b",
        ] {
            assert!(checked(path).is_err(), "{path:?}");
        }
        assert!(checked(&"a/".repeat(3000)).is_err());

        assert_eq!(split("app.ini").unwrap(), ("", "app.ini"));
        assert_eq!(split("etc/conf/app.ini").unwrap(), ("etc/conf", "app.ini"));
        assert!(split("").is_err());
        for name in ["a/b", "", "..", ".rizzy-part-x"] {
            assert!(check_file_name(name).is_err(), "{name:?}");
        }
    }

    #[test]
    fn a_listing_survives_any_name() {
        let printed = b"d\x004096\x002026-12-27T18:28:23.1234567890\x00755\x000\x000\x00d\x00line\nbreak\x00\x00\
            l\x007\x002026-12-27T18:28:23.0\x00777\x00999\x00999\x00N\x00gone\x00/nowhere\x00\
            f\x0012\x002026-12-27T18:28:23.0\x00600\x00999\x00999\x00f\x00\xff.db\x00\x00\
            f\x0012\x002026-12-27T18:28:23.0\x00600\x000\x000\x00f\x00.rizzy-part-abc\x00\x00\
            l\x007\x002026-12-27T18:28:23.0\x00777\x000\x000\x00f\x00out\x00/etc/passwd\x00\
            \x00gone\x00out\x00\x00i\x00o\x00";
        let Listing { entries, truncated } = listing(printed);

        assert!(!truncated);
        assert_eq!(entries.len(), 4);
        assert_eq!(
            (entries[0].name.as_str(), entries[0].kind),
            ("line\nbreak", Kind::Folder)
        );
        assert_eq!(entries[0].modified, "2026-12-27T18:28:23Z");
        assert_eq!(entries[0].target, None);
        assert_eq!(entries[1].target.as_deref(), Some("/nowhere"));
        assert_eq!((entries[1].kind, entries[1].leads_to), (Kind::Link, None));
        assert!(!entries[1].outside);
        assert!(entries[3].outside && entries[3].leads_to.is_none());
        assert!(entries[1].reachable && !entries[2].reachable);
        assert_eq!(listing(b"").entries, []);
    }

    #[test]
    fn a_helper_is_nobodys_part_and_makes_no_image_come() {
        let args = helper("wiki_data", false, "rizzy-hub-files-1", &[]);

        assert!(args.contains(&"--pull=never".to_owned()));
        assert!(args.contains(&"--network=none".to_owned()));
        assert!(args.contains(&"wiki_data:/volume:ro".to_owned()));
        assert!(args.contains(&"rizzy.helper=wiki_data".to_owned()));
        assert!(
            !args
                .iter()
                .any(|arg| arg.contains("rizzy.stack") || arg.contains("rizzy.database"))
        );
        assert!(helper("wiki_data", true, "x", &[]).contains(&"wiki_data:/volume".to_owned()));
    }

    #[test]
    fn every_answer_of_a_script_has_words() {
        for (code, words) in [
            (MISSING, "not there"),
            (OUTSIDE, "out of the volume"),
            (TAKEN, "already"),
            (CHANGED, "changed"),
            (CUT_OFF, "arrived"),
        ] {
            let error = refusal(Runtime::Podman, Some(code), b"").to_string();
            assert!(error.contains(words), "{error}");
        }
        assert!(matches!(
            refusal(
                Runtime::Docker,
                Some(125),
                b"docker: Error response from daemon: No such image: debian:trixie-slim"
            ),
            FileError::NoHelper
        ));
        assert!(matches!(refusal(Runtime::Podman, Some(137), b""), FileError::Ended));
        let error = refusal(Runtime::Podman, Some(1), b"mkdir: No space left on device\n");
        assert!(error.to_string().contains("No space left"));
    }
}
