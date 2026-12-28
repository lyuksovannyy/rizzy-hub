//! Volume archives: `podman volume export` gzipped into a file on this machine, and the way back.
//! Also how a repository reaches the machine that builds its images: as a volume.
//!
//! Archives land on the hub's disk first so a service is stopped only for as long as its
//! volumes take to copy, never for as long as a slow S3 upload takes.
//!
//! A restore unpacks an archive into a folder of the volume, beside the present files, and puts
//! it in their place by renames once all of it is there.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use flate2::Compression;
use flate2::write::{GzDecoder, GzEncoder};
use serde::Deserialize;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::Mutex;

use crate::containers::{bare_id, check_name};
use crate::labels::{HELPER_LABEL, SOURCE_LABEL, STACK_LABEL, WORK_HELPER, helper_name};
use crate::volume_files::{FileError, Input};
use crate::{Action, Containers, OpsError, Result};

const CHUNK: usize = 1024 * 1024;

/// How much of a file that is replaced in an archive is kept to compare with. The hub edits none
/// that is larger.
const MAX_REPLACED: u64 = 1024 * 1024;

/// Copying a large volume over a slow link is the long part...
const TIMEOUT: Duration = Duration::from_secs(4 * 60 * 60);

/// What helper containers on a volume run: a volume's files and terminal everywhere, and `tar`
/// where there is no `volume export` or `volume import`, which is with Docker and on the hub's own
/// machine, where `podman` is the remote client. It is the hub image's own base, so it is quick to
/// pull.
pub const HELPER_IMAGE: &str = "docker.io/library/debian:trixie-slim";

// A restore unpacks into `.rizzy-restore` inside the volume, and the present files wait in
// `.rizzy-old` for the end of the swap. Neither is part of a backup.

/// Prints how many bytes the volume's disk has left, once what a cut-off restore left is gone.
const ROOM: &str = r#"cd /volume || exit 1
rm -rf --one-file-system -- .rizzy-restore || exit 1
df --output=avail --block-size=1 . | tail -n 1
"#;

/// The archive comes on stdin. `tar` unlinks before it writes, and makes a link that leads out only
/// after everything else, so it never writes through one. The folder starts with the volume's own
/// owner and mode, for an archive that doesn't say them.
const STAGE: &str = r#"cd /volume || exit 1
rm -rf --one-file-system -- .rizzy-restore && mkdir -- .rizzy-restore || exit 1
chown --reference=. -- .rizzy-restore && chmod --reference=. -- .rizzy-restore || exit 1
exec tar --extract --gzip --numeric-owner --same-owner --same-permissions --anchored \
    --exclude=./.rizzy-restore --exclude=./.rizzy-old --exclude=.rizzy-restore --exclude=.rizzy-old \
    --file=- --directory=.rizzy-restore
"#;

/// Renames within one disk. When one of them fails, everything goes back to where it was. Says `left`
/// when it is done and what was there before can't be deleted.
const SWAP: &str = r#"cd /volume || exit 1
[ -d .rizzy-restore ] && [ ! -L .rizzy-restore ] || exit 40
rm -rf --one-file-system -- .rizzy-old && mkdir -- .rizzy-old || exit 1
present() {
    find . -mindepth 1 -maxdepth 1 ! -name .rizzy-restore ! -name .rizzy-old -exec mv -t "$1" -- {} +
}
into_place() {
    find "$1" -mindepth 1 -maxdepth 1 -exec mv -t . -- {} +
}
if ! present .rizzy-old; then
    into_place .rizzy-old && rmdir -- .rizzy-old
    exit 1
fi
if ! into_place .rizzy-restore; then
    present .rizzy-restore && into_place .rizzy-old && rmdir -- .rizzy-old
    exit 1
fi
chown --reference=.rizzy-restore -- . && chmod --reference=.rizzy-restore -- . || exit 1
rm -rf --one-file-system -- .rizzy-restore .rizzy-old
[ ! -e .rizzy-old ] || echo left
"#;

const HOLDS_LEFTOVERS: &str = r#"cd /volume || exit 1
for left in .rizzy-restore .rizzy-old; do
    if [ -e "$left" ] || [ -L "$left" ]; then echo holds; exit; fi
done
"#;

const UNSTAGE: &str = "rm -rf --one-file-system -- /volume/.rizzy-restore";

/// Removing or renaming what a volume holds: nothing is copied, but there can be a lot of it.
const STEP_TIMEOUT: Duration = Duration::from_secs(60 * 60);

const PULL_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const HAND_OVER_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// One hand-over at a time: two of the same platform would share the hub's copy, and the first to
/// end would take it from the other.
static HANDING_OVER: Mutex<()> = Mutex::const_new(());

impl Containers {
    pub async fn has_helper(&self) -> Result<bool> {
        Ok(self.image(HELPER_IMAGE).await?.is_some())
    }

    /// Gets the helper's image onto this machine: it is there, or it is pulled, or `hub`, the
    /// engine of the hub's own machine, hands it over.
    pub async fn ensure_helper(&self, hub: &Containers) -> Result<()> {
        if self.has_helper().await? {
            return Ok(());
        }
        let refused = match self.pull(HELPER_IMAGE).await {
            Ok(()) => return Ok(()),
            Err(error) if self.is_local() => return Err(error),
            Err(error) => error,
        };
        let platform = self.run(self.runtime().platform()).await?;

        self.hand_over(hub, HELPER_IMAGE, platform.trim(), HELPER_IMAGE)
            .await
            .map_err(|error| OpsError::Failed {
                program: format!("{} pull", self.runtime().program()),
                stderr: format!("{refused}\nThe hub could not hand it over either: {error}"),
            })
    }

    /// Puts the hub's `image` for `platform` on this machine as `name`. The hub's own tag stays
    /// where it is: its backups run on it. So another platform's image is pulled by its digest,
    /// sent by its ID, and the hub's copy removed by its ID.
    pub async fn hand_over(&self, hub: &Containers, image: &str, platform: &str, name: &str) -> Result<()> {
        let _one = HANDING_OVER.lock().await;

        let (id, borrowed) = match hub.image(image).await? {
            Some((id, own)) if same_platform(&own, platform) => (id, false),
            _ => {
                let reference = hub.reference_for(image, platform).await?;
                let before = hub.images().await?;
                hub.pull(&reference).await?;
                let (id, _) = hub.image(&reference).await?.ok_or_else(|| OpsError::Failed {
                    program: format!("{} pull", hub.runtime().program()),
                    stderr: format!("{reference} is not there after it was pulled"),
                })?;
                let borrowed = !before.iter().any(|image| image.id == id);
                (id, borrowed)
            }
        };
        let loaded = self.load_image(hub, &id).await;
        if borrowed {
            // Not forced: a container somebody started from it meanwhile keeps it.
            let _ = hub.remove_image(&id).await;
        }
        let loaded = self.runtime().image_reference(&loaded?);

        self.run(&["tag", &loaded, name]).await.map(drop)
    }

    /// The ID and the platform of an image that is on the machine.
    async fn image(&self, reference: &str) -> Result<Option<(String, String)>> {
        let format = "{{.Id}} {{.Os}}/{{.Architecture}}";
        match self.run(&["image", "inspect", "--format", format, reference]).await {
            Ok(printed) => Ok(printed
                .trim()
                .split_once(' ')
                .map(|(id, platform)| (bare_id(id), platform.to_owned()))),
            Err(OpsError::Failed { stderr, .. }) if self.runtime().no_such_image(&stderr) => Ok(None),
            Err(error) => Err(error),
        }
    }

    async fn pull(&self, reference: &str) -> Result<()> {
        let output = self.exec_for(&["pull", "--quiet", reference], PULL_TIMEOUT).await?;
        if output.status.success() {
            return Ok(());
        }

        Err(failed(&format!("{} pull", self.runtime().program()), &output.stderr))
    }

    /// `image` by the digest its registry has for `platform`.
    async fn reference_for(&self, image: &str, platform: &str) -> Result<String> {
        let list = self.run(&["manifest", "inspect", image]).await?;
        let digest = digest_for(&list, platform).ok_or_else(|| OpsError::Failed {
            program: format!("{} manifest inspect", self.runtime().program()),
            stderr: format!("{image} has no version for {platform}"),
        })?;
        let repository = match image.rsplit_once(':') {
            Some((repository, tag)) if !tag.contains('/') => repository,
            _ => image,
        };

        Ok(format!("{repository}@{digest}"))
    }

    /// Streams an image of the hub's into this machine's engine and returns the ID it has there,
    /// which with Docker is another one.
    async fn load_image(&self, hub: &Containers, id: &str) -> Result<String> {
        let mut save = hub.command(&["save", id])?;
        save.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut save = save.spawn().map_err(|source| hub.spawn_error(source))?;
        let saved: Stdio = save.stdout.take().expect("stdout is piped").try_into()?;
        let mut load = self.command(&["load"])?;
        load.stdin(saved).stdout(Stdio::piped()).stderr(Stdio::piped());
        let load = load.spawn().map_err(|source| self.spawn_error(source))?;

        let both = async { tokio::try_join!(save.wait_with_output(), load.wait_with_output()) };
        let (save, load) = tokio::time::timeout(HAND_OVER_TIMEOUT, both)
            .await
            .map_err(|_| OpsError::TimedOut {
                program: format!("{} load", self.runtime().program()),
            })??;
        // The one that reads fails too when the one that writes does, so that one is named first.
        for (output, program) in [
            (&save, format!("{} save", hub.runtime().program())),
            (&load, format!("{} load", self.runtime().program())),
        ] {
            if !output.status.success() {
                return Err(failed(&program, &output.stderr));
            }
        }
        let printed = String::from_utf8_lossy(&load.stdout).into_owned();

        loaded_id(&printed).ok_or_else(|| OpsError::Parse {
            program: format!("{} load", self.runtime().program()),
            message: printed,
        })
    }

    /// Whether the engine has a `volume export` and `volume import` of its own, which is so on a Podman
    /// server. With Docker and on the hub's own machine a helper container runs `tar`.
    pub fn exports_volumes(&self) -> bool {
        !self.is_local() && self.runtime().exports_volumes()
    }

    /// Writes the volume's contents to `path` as a gzipped tar and returns the archive's size. Where
    /// the engine has no export of its own, the helper image should be there (`ensure_helper`), or the
    /// engine fetches it now.
    pub async fn export_volume(&self, volume: &str, path: &Path) -> Result<u64> {
        if !self.exports_volumes() {
            return self.export_with_tar(volume, path).await;
        }
        check_name(volume)?;

        self.export_with(&["volume", "export", volume], path).await
    }

    /// `export_volume` through a helper container on every machine. It leaves out what a restore that
    /// was cut off left in the volume.
    pub async fn export_with_tar(&self, volume: &str, path: &Path) -> Result<u64> {
        check_name(volume)?;
        let helper = helper_name(WORK_HELPER);
        let args = tar_in_a_helper(volume, true, &helper);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();

        let exported = self.export_with(&args, path).await;
        if exported.is_err() {
            // Its client is gone, which doesn't end the container.
            let _ = self.act(&helper, Action::Remove).await;
        }

        exported
    }

    async fn export_with(&self, args: &[&str], path: &Path) -> Result<u64> {
        let mut command = self.command(args)?;
        command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .stdin(Stdio::null());

        let mut child = command.spawn().map_err(|source| self.spawn_error(source))?;
        let mut stdout = child.stdout.take().expect("stdout is piped");
        let mut file = tokio::fs::File::create(path).await?;

        let copied = tokio::time::timeout(TIMEOUT, gzip(&mut stdout, &mut file))
            .await
            .map_err(|_| OpsError::TimedOut {
                program: "podman volume export".into(),
            })
            .and_then(|copied| copied.map_err(OpsError::from));
        if copied.is_err() {
            // Nothing reads the export any more, so waiting on it would block on a full pipe for
            // good, with the service still stopped.
            let _ = child.kill().await;
            return copied;
        }
        let output = child.wait_with_output().await?;
        if !output.status.success() {
            return Err(failed("podman volume export", &output.stderr));
        }

        copied
    }

    /// Replaces the volume with the archive at `path`: it is removed, created empty, then filled,
    /// so no file from before the restore survives it. No container may be using the volume.
    pub async fn import_volume(&self, volume: &str, stack: &str, path: &Path) -> Result<()> {
        check_name(volume)?;
        check_name(stack)?;
        let label = format!("{}={stack}", crate::compose::STACK_LABEL);

        let source = format!("{SOURCE_LABEL}=true");

        self.run(&["volume", "rm", "--force", volume]).await?;
        self.run(&["volume", "create", "--label", &label, "--label", &source, volume])
            .await?;

        let helper = helper_name(WORK_HELPER);
        let args = match self.exports_volumes() {
            true => ["volume", "import", volume, "-"].map(str::to_owned).to_vec(),
            false => tar_in_a_helper(volume, false, &helper),
        };
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let filled = self.fill_with(&args, path).await;
        if filled.is_err() && !self.exports_volumes() {
            let _ = self.act(&helper, Action::Remove).await;
        }

        filled
    }

    async fn fill_with(&self, args: &[&str], path: &Path) -> Result<()> {
        let mut command = self.command(args)?;
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());

        let mut child = command.spawn().map_err(|source| self.spawn_error(source))?;
        let mut stdin = child.stdin.take().expect("stdin is piped");
        let mut file = tokio::fs::File::open(path).await?;

        let copied = tokio::time::timeout(TIMEOUT, gunzip(&mut file, &mut stdin)).await;
        drop(stdin);
        let Ok(copied) = copied else {
            let _ = child.kill().await;
            return Err(OpsError::TimedOut {
                program: "podman volume import".into(),
            });
        };
        let output = child.wait_with_output().await?;
        if !output.status.success() {
            return Err(failed("podman volume import", &output.stderr));
        }

        copied.map(drop).map_err(OpsError::from)
    }
}

/// A `run` of `tar` in a helper on the volume, which streams over stdout or stdin.
fn tar_in_a_helper(volume: &str, export: bool, name: &str) -> Vec<String> {
    let label = format!("{HELPER_LABEL}={volume}");
    let mount = format!("{volume}:/volume{}", if export { ":ro" } else { "" });
    let mut args = vec![
        "run",
        "--rm",
        "--interactive",
        "--quiet",
        "--network=none",
        "--stop-signal=SIGKILL",
        "--name",
        name,
        "--label",
        &label,
        "--entrypoint",
        "tar",
        "--volume",
        &mount,
        HELPER_IMAGE,
        "--numeric-owner",
        "--directory",
        "/volume",
    ];
    args.extend(if export {
        [
            "--create",
            "--anchored",
            "--exclude=./.rizzy-restore",
            "--exclude=./.rizzy-old",
            "--file",
            "-",
            ".",
        ]
        .as_slice()
    } else {
        ["--extract", "--file", "-"].as_slice()
    });

    args.into_iter().map(str::to_owned).collect()
}

/// A restore, in the order its parts are called. `stage_volume` touches no file that is in use, and
/// the engine's helper image has to be there (`ensure_helper`).
impl Containers {
    /// Makes the volume with the stack's label if there is none, and answers whether it did.
    pub async fn make_volume(&self, volume: &str, stack: &str) -> Result<bool> {
        check_name(stack)?;
        if self.volume(volume).await?.is_some() {
            return Ok(false);
        }
        let label = format!("{}={stack}", crate::compose::STACK_LABEL);
        self.run(&["volume", "create", "--label", &label, volume]).await?;

        Ok(true)
    }

    /// How many bytes fit beside what the volume holds now.
    pub async fn room_beside(&self, volume: &str) -> std::result::Result<u64, FileError> {
        let printed = self.work(volume, true, ROOM, Input::Nothing, STEP_TIMEOUT).await?;
        let printed = String::from_utf8_lossy(&printed).trim().to_owned();

        printed.parse().map_err(|_| {
            FileError::Engine(OpsError::Parse {
                program: "df".into(),
                message: printed,
            })
        })
    }

    /// Unpacks the archive at `path` inside the volume, beside what is there.
    pub async fn stage_volume(&self, volume: &str, path: &Path) -> std::result::Result<(), FileError> {
        let archive = File::open(path)?;

        self.work(volume, true, STAGE, Input::File(archive), TIMEOUT)
            .await
            .map(drop)
            .map_err(first_complaints)
    }

    /// Puts what was staged in the place of what is there, and answers whether that is gone: it can
    /// be left in `.rizzy-old`. No container may be using the volume.
    pub async fn swap_staged(&self, volume: &str) -> std::result::Result<bool, FileError> {
        self.work(volume, true, SWAP, Input::Nothing, STEP_TIMEOUT)
            .await
            .map(|printed| printed.trim_ascii() != b"left")
            .map_err(first_complaints)
    }

    /// Whether a restore left something in the volume: what it unpacked, or the files from before it.
    pub async fn holds_leftovers(&self, volume: &str) -> std::result::Result<bool, FileError> {
        self.work(volume, false, HOLDS_LEFTOVERS, Input::Nothing, STEP_TIMEOUT)
            .await
            .map(|printed| printed.trim_ascii() == b"holds")
    }

    /// Takes what was staged away again. Nothing happens where nothing was.
    pub async fn unstage(&self, volume: &str) -> std::result::Result<(), FileError> {
        self.work(volume, true, UNSTAGE, Input::Nothing, STEP_TIMEOUT)
            .await
            .map(drop)
    }
}

/// `tar` complains about every file that didn't fit; the first ones say why.
fn first_complaints(error: FileError) -> FileError {
    const MOST: usize = 3;

    match error {
        FileError::Engine(OpsError::Failed { program, stderr }) => FileError::Engine(OpsError::Failed {
            program,
            stderr: stderr.lines().take(MOST).collect::<Vec<_>>().join("\n"),
        }),
        error => error,
    }
}

impl Containers {
    /// Copies a repository archive from GitHub or Forgejo into `volume`, without the single
    /// top folder those archives wrap everything in, and returns where the volume's files are
    /// on the machine, for `podman build` to use as its context.
    ///
    /// The volume is emptied first, so one of that name the hub didn't make is refused. Copies from
    /// before `SOURCE_LABEL` have only the stack's.
    pub async fn import_source(&self, volume: &str, stack: &str, archive: &Path) -> Result<String> {
        if let Some(found) = self.volume(volume).await? {
            let is_ours = found.labels.contains_key(SOURCE_LABEL)
                || found.labels.get(STACK_LABEL).is_some_and(|theirs| theirs == stack);
            if !is_ours {
                return Err(not_a_copy(volume));
            }
        }
        let stripped = archive.with_extension("stripped.tar.gz");
        let (from, to) = (archive.to_owned(), stripped.clone());
        tokio::task::spawn_blocking(move || strip_top_folder(&from, &to))
            .await
            .map_err(|error| OpsError::Io(std::io::Error::other(error)))??;

        let imported = self.import_volume(volume, stack, &stripped).await;
        let _ = tokio::fs::remove_file(&stripped).await;
        imported?;

        let mountpoint = self
            .run(&["volume", "inspect", "--format", "{{.Mountpoint}}", volume])
            .await?
            .trim()
            .to_owned();
        if !mountpoint.starts_with('/') {
            return Err(OpsError::Invalid {
                what: "volume mountpoint",
                value: mountpoint,
            });
        }

        Ok(mountpoint)
    }
}

fn not_a_copy(volume: &str) -> OpsError {
    OpsError::Invalid {
        what: "volume",
        value: format!(
            "{volume} was not made by the hub, which needs that name for its copy of the repository while it \
             builds. Move its data to a volume with another name and remove it"
        ),
    }
}

impl Containers {
    /// Gets a service's images built on its machine from the repository archive the hub
    /// downloaded, and returns what the builds printed. Podman builds later, as steps of the
    /// deploy, from a copy of the repository in a volume; Docker builds here, each context
    /// streamed to its daemon.
    pub async fn prepare_builds(&self, stack: &mut crate::Stack, compose_dir: &str, archive: &Path) -> Result<String> {
        if self.runtime().builds_on_its_machine() {
            let source = stack.source_volume();
            if stack.volumes.iter().any(|volume| volume.source == source) {
                return Err(not_a_copy(&source));
            }
            let root = self.import_source(&source, &stack.name, archive).await?;
            stack.locate_builds(&root, compose_dir)?;
            return Ok(String::new());
        }

        let mut output = String::new();
        for build in stack.streamed_builds(compose_dir)? {
            output.push_str(&format!("▸ Build {}\n", build.service));
            output.push_str(&self.build_streamed(&build, archive).await?);
        }

        Ok(output)
    }

    async fn build_streamed(&self, build: &crate::StreamedBuild, archive: &Path) -> Result<String> {
        let context = archive.with_extension(format!("{}.context.tar.gz", build.service));
        let (from, to, folder) = (archive.to_owned(), context.clone(), PathBuf::from(&build.context));
        tokio::task::spawn_blocking(move || keep_folder(&from, &to, &folder))
            .await
            .map_err(|error| OpsError::Io(std::io::Error::other(error)))??;

        let args: Vec<&str> = build.args.iter().map(String::as_str).collect();
        let built = async {
            let mut command = self.command(&args)?;
            command
                .stdin(File::open(&context)?)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            let child = command.spawn().map_err(|source| self.spawn_error(source))?;
            let output = tokio::time::timeout(crate::compose::BUILD_TIMEOUT, child.wait_with_output())
                .await
                .map_err(|_| OpsError::TimedOut {
                    program: "docker build".into(),
                })??;

            let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
            text.push_str(&String::from_utf8_lossy(&output.stderr));
            if output.status.success() {
                Ok(text)
            } else {
                Err(OpsError::Failed {
                    program: "docker build".into(),
                    stderr: text.trim().to_owned(),
                })
            }
        }
        .await;
        let _ = tokio::fs::remove_file(&context).await;

        built
    }
}

/// The list a registry has under a tag, as both engines print it.
#[derive(Deserialize)]
struct ManifestList {
    #[serde(default)]
    manifests: Vec<Manifest>,
}

#[derive(Deserialize)]
struct Manifest {
    digest: String,
    #[serde(default)]
    platform: Platform,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Platform {
    architecture: String,
    os: String,
}

/// The digest of the image for `platform`, checked, because it becomes part of an argument.
fn digest_for(list: &str, platform: &str) -> Option<String> {
    let list: ManifestList = serde_json::from_str(list).ok()?;

    list.manifests
        .into_iter()
        .find(|manifest| {
            let Platform { os, architecture } = &manifest.platform;
            same_platform(&format!("{os}/{architecture}"), platform)
        })
        .map(|manifest| manifest.digest)
        .filter(|digest| {
            digest
                .strip_prefix("sha256:")
                .is_some_and(|hex| hex.len() == 64 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
        })
}

/// Whether two of `linux/arm64/v8` name the same system and processor, whatever the variant.
fn same_platform(one: &str, other: &str) -> bool {
    let parts = |platform: &str| {
        let mut parts = platform.split('/').map(str::to_owned);
        (parts.next(), parts.next())
    };

    parts(one) == parts(other)
}

/// The ID in `Loaded image: sha256:…`, or `Loaded image ID: sha256:…` with Docker.
fn loaded_id(printed: &str) -> Option<String> {
    let line = printed.lines().rfind(|line| line.starts_with("Loaded image"))?;
    let (_, id) = line.rsplit_once("sha256:")?;

    (id.len() == 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit())).then(|| id.to_owned())
}

/// What a volume's archive holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Contents {
    pub files: u64,
    /// The room it takes once it is unpacked, on a disk with blocks of 4 KiB.
    pub bytes: u64,
    /// The first device or pipe in it, if there is one. An app can have made a pipe in its volume,
    /// but nobody has to take one from outside.
    pub special: Option<String>,
}

/// Reads the gzipped tar at `path` to its end marker, so a damaged one or one cut short is never
/// taken for a whole one, and refuses names that lead out of it. It is slow: call it where blocking
/// is allowed.
pub fn check(path: &Path) -> io::Result<Contents> {
    check_reader(File::open(path)?)
}

/// `check` for an archive that is `size` bytes of a larger file, from `offset`.
pub fn check_part(path: &Path, offset: u64, size: u64) -> io::Result<Contents> {
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(offset))?;

    check_reader(file.take(size))
}

fn check_reader(reader: impl Read) -> io::Result<Contents> {
    read_through(reader).map_err(|error| io::Error::other(format!("The archive can't be used: {error}.")))
}

fn read_through(reader: impl Read) -> io::Result<Contents> {
    let gzip = flate2::bufread::GzDecoder::new(BufReader::with_capacity(CHUNK, reader));
    let mut archive = tar::Archive::new(Watched {
        inner: gzip,
        ended: false,
    });
    let mut contents = Contents::default();

    for entry in archive.entries()? {
        let entry = entry?;
        let path = entry.path()?.into_owned();
        if leads_out(&path) {
            return Err(io::Error::other(format!("{} leads out of the archive", path.display())));
        }
        match entry.header().entry_type() {
            tar::EntryType::Regular | tar::EntryType::Continuous | tar::EntryType::GNUSparse => {
                contents.files += 1;
                contents.bytes = contents.bytes.saturating_add(on_disk(entry.size()));
            }
            tar::EntryType::Directory | tar::EntryType::Symlink => {
                contents.bytes = contents.bytes.saturating_add(on_disk(1));
            }
            tar::EntryType::Link => {
                let target = entry.link_name()?.unwrap_or_default().into_owned();
                if leads_out(&target) {
                    return Err(io::Error::other(format!(
                        "{} is a hard link to {}, outside the archive",
                        path.display(),
                        target.display()
                    )));
                }
            }
            tar::EntryType::XGlobalHeader => {}
            _ => contents.special = contents.special.or_else(|| Some(path.display().to_string())),
        }
    }

    // Two blocks of zeros end a tar. The first one ended the loop, unless the data did.
    let mut rest = archive.into_inner();
    let mut second = [0; 512];
    if rest.ended || rest.read_exact(&mut second).is_err() || second != [0; 512] {
        return Err(io::Error::other("it is cut short"));
    }
    io::copy(&mut rest, &mut io::sink())?;
    if !rest.inner.into_inner().fill_buf()?.is_empty() {
        return Err(io::Error::other("something follows its end"));
    }

    Ok(contents)
}

/// Remembers whether the reader has nothing more, which `tar` takes for a good end.
struct Watched<R> {
    inner: R,
    ended: bool,
}

impl<R: Read> Read for Watched<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read = self.inner.read(buffer)?;
        self.ended |= read == 0 && !buffer.is_empty();

        Ok(read)
    }
}

fn leads_out(path: &Path) -> bool {
    path.components()
        .any(|part| !matches!(part, Component::Normal(_) | Component::CurDir))
}

fn on_disk(size: u64) -> u64 {
    size.div_ceil(4096).saturating_mul(4096)
}

/// What stands in front of a file of `size` bytes in a tar.
pub fn tar_header(name: &str, size: u64, modified: u64) -> Vec<u8> {
    let mut header = tar::Header::new_gnu();
    header.set_size(size);
    header.set_mode(0o600);
    header.set_mtime(modified);
    let mut builder = tar::Builder::new(Vec::new());
    builder
        .append_data(&mut header, name, io::empty())
        .expect("a relative name fits, and writing to memory works");

    builder.get_ref().clone()
}

/// How many zeros follow a file of `size` bytes in a tar.
pub fn tar_padding(size: u64) -> usize {
    (size.next_multiple_of(BLOCK) - size) as usize
}

const BLOCK: u64 = 512;

/// The end of a tar.
pub const TAR_END: [u8; 1024] = [0; 1024];

/// A file in a tar that isn't compressed, and where its bytes are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub name: String,
    pub offset: u64,
    pub size: u64,
}

/// More files than this don't belong to one backup.
const MOST_MEMBERS: usize = 2000;

/// The files of the tar at `path`, which holds nothing but files and ends where it should.
pub fn members(path: &Path) -> io::Result<Vec<Member>> {
    let file = File::open(path)?;
    let length = file.metadata()?.len();
    let mut archive = tar::Archive::new(file);
    let mut members = Vec::new();
    for entry in archive.entries_with_seek()? {
        members.push(member(&entry?)?);
        if members.len() > MOST_MEMBERS {
            return Err(io::Error::other("it holds too many files"));
        }
    }

    let end = members
        .last()
        .map_or(0, |last| last.offset + last.size.next_multiple_of(BLOCK));
    let mut file = archive.into_inner();
    let mut rest = Vec::new();
    file.seek(SeekFrom::Start(end))?;
    // GNU tar fills its last 10 KiB up.
    file.take(10 * 1024 + 1).read_to_end(&mut rest)?;
    if rest.len() < TAR_END.len() || end + rest.len() as u64 != length || rest.iter().any(|byte| *byte != 0) {
        return Err(io::Error::other("it is cut short, or something follows its end"));
    }

    Ok(members)
}

/// The first file of the tar at `path`, which may still be growing. `None` while its header isn't
/// there.
pub fn first_member(path: &Path) -> io::Result<Option<Member>> {
    let file = File::open(path)?;
    if file.metadata()?.len() < BLOCK {
        return Ok(None);
    }
    let first = tar::Archive::new(file)
        .entries()?
        .next()
        .transpose()?
        .map(|entry| member(&entry));

    first.transpose()
}

fn member<R: Read>(entry: &tar::Entry<R>) -> io::Result<Member> {
    let name = entry.path()?;
    let name = name
        .to_str()
        .ok_or_else(|| io::Error::other("a name in it isn't text"))?;
    if entry.header().entry_type() != tar::EntryType::Regular {
        return Err(io::Error::other(format!("{name} is no file")));
    }

    Ok(Member {
        name: name.to_owned(),
        offset: entry.raw_file_position(),
        size: entry.size(),
    })
}

/// How many bytes are left on the disk that holds `path` on this machine.
pub fn room_at(path: &Path) -> io::Result<u64> {
    let disk = nix::sys::statvfs::statvfs(path)?;

    Ok((disk.blocks_available() as u64).saturating_mul(disk.fragment_size() as u64))
}

/// Rewrites a gzipped tar without its first path component. Only files, folders and symlinks
/// are kept; anything that would land outside the archive's root is dropped.
pub fn strip_top_folder(from: &Path, to: &Path) -> std::io::Result<()> {
    keep_folder(from, to, Path::new("."))
}

/// Like `strip_top_folder`, keeping only what is under `folder` of the repository and
/// putting that at the root. `.` keeps everything.
pub fn keep_folder(from: &Path, to: &Path, folder: &Path) -> std::io::Result<()> {
    let folder: PathBuf = folder
        .components()
        .filter(|c| matches!(c, Component::Normal(_)))
        .collect();
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(File::open(from)?));
    let mut builder = tar::Builder::new(GzEncoder::new(File::create(to)?, Compression::fast()));

    for entry in archive.entries()? {
        let mut entry = entry?;
        let path: PathBuf = entry.path()?.components().skip(1).collect();
        let Ok(path) = path.strip_prefix(&folder).map(Path::to_owned) else {
            continue;
        };
        if path.as_os_str().is_empty() || path.components().any(|c| !matches!(c, Component::Normal(_))) {
            continue;
        }

        copy_entry(&mut builder, &mut entry, &path)?;
    }

    builder.into_inner()?.finish()?.flush()
}

type Tarball = tar::Builder<GzEncoder<File>>;

/// Files, folders and symlinks; anything else in an archive is left out.
fn copy_entry<R: Read>(builder: &mut Tarball, entry: &mut tar::Entry<R>, path: &Path) -> std::io::Result<()> {
    let mut header = entry.header().clone();

    match header.entry_type() {
        tar::EntryType::Regular | tar::EntryType::Continuous => builder.append_data(&mut header, path, entry),
        tar::EntryType::Directory => builder.append_data(&mut header, path, std::io::empty()),
        tar::EntryType::Symlink => {
            let target = entry.link_name()?.map(|t| t.into_owned()).unwrap_or_default();
            builder.append_link(&mut header, path, target)
        }
        _ => Ok(()),
    }
}

/// Rewrites a repository's archive with `files` in place of its own, by their path in the
/// repository, and returns what those of them that were there before held. One that would land
/// in or on something other than a folder or a file is refused: a symlink could lead it out of
/// the repository.
pub fn overlay(
    from: &Path,
    to: &Path,
    files: &BTreeMap<PathBuf, Vec<u8>>,
) -> std::io::Result<BTreeMap<PathBuf, Vec<u8>>> {
    if let Some(path) = files
        .keys()
        .find(|path| path.as_os_str().is_empty() || path.components().any(|c| !matches!(c, Component::Normal(_))))
    {
        return Err(refused(path, "is not a path inside the repository"));
    }

    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(File::open(from)?));
    let mut builder = tar::Builder::new(GzEncoder::new(File::create(to)?, Compression::fast()));
    let mut top = None;
    let mut replaced = BTreeMap::new();
    let mut modes = BTreeMap::new();
    for entry in archive.entries()? {
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        if kind == tar::EntryType::XGlobalHeader {
            continue;
        }
        let whole = entry.path()?.into_owned();
        let path: PathBuf = whole.components().skip(1).collect();
        let first = whole.components().next().map(|first| PathBuf::from(first.as_os_str()));
        top = top.or(first);

        let folder = kind == tar::EntryType::Directory;
        if let Some(below) = files
            .keys()
            .find(|file| !folder && *file != &path && file.starts_with(&path))
        {
            return Err(refused(
                below,
                &format!("lies below {}, which is no folder", path.display()),
            ));
        }
        if !files.contains_key(&path) {
            copy_entry(&mut builder, &mut entry, &whole)?;
            continue;
        }
        if !matches!(kind, tar::EntryType::Regular | tar::EntryType::Continuous) {
            return Err(refused(&path, "is a folder or a link in the repository"));
        }
        let mut before = Vec::new();
        modes.insert(path.clone(), entry.header().mode()?);
        (&mut entry).take(MAX_REPLACED).read_to_end(&mut before)?;
        replaced.insert(path, before);
    }

    let top = top.unwrap_or_else(|| "source".into());
    for (path, bytes) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(modes.get(path).copied().unwrap_or(0o644));
        builder.append_data(&mut header, top.join(path), bytes.as_slice())?;
    }
    builder.into_inner()?.finish()?.flush()?;

    Ok(replaced)
}

fn refused(path: &Path, why: &str) -> std::io::Error {
    std::io::Error::other(format!("{} can't be overridden: it {why}.", path.display()))
}

/// Compresses everything `reader` yields into `writer` and returns the compressed size.
pub async fn gzip<R, W>(reader: &mut R, writer: &mut W) -> std::io::Result<u64>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut encoder = GzEncoder::new(Vec::with_capacity(CHUNK), Compression::default());
    let mut buffer = vec![0; CHUNK];
    let mut written = 0;

    loop {
        let read = reader.read(&mut buffer).await?;
        if read == 0 {
            break;
        }
        encoder.write_all(&buffer[..read])?;
        written += drain(encoder.get_mut(), writer).await?;
    }

    let mut rest = encoder.finish()?;
    written += drain(&mut rest, writer).await?;
    writer.flush().await?;

    Ok(written)
}

/// Decompresses a gzip stream from `reader` into `writer` and returns the uncompressed size.
/// A truncated archive is an error, so a half-uploaded backup is never restored as if whole.
pub async fn gunzip<R, W>(reader: &mut R, writer: &mut W) -> std::io::Result<u64>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut decoder = GzDecoder::new(Vec::with_capacity(CHUNK));
    let mut buffer = vec![0; CHUNK];
    let mut written = 0;

    loop {
        let read = reader.read(&mut buffer).await?;
        if read == 0 {
            break;
        }
        decoder.write_all(&buffer[..read])?;
        written += drain(decoder.get_mut(), writer).await?;
    }

    let mut rest = decoder.finish()?;
    written += drain(&mut rest, writer).await?;
    writer.flush().await?;

    Ok(written)
}

async fn drain<W: AsyncWrite + Unpin>(buffer: &mut Vec<u8>, writer: &mut W) -> std::io::Result<u64> {
    let len = buffer.len() as u64;
    writer.write_all(buffer).await?;
    buffer.clear();

    Ok(len)
}

fn failed(program: &str, stderr: &[u8]) -> OpsError {
    OpsError::Failed {
        program: program.into(),
        stderr: String::from_utf8_lossy(stderr).trim().to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_platforms_image_is_found_by_its_digest() {
        let digest = |of: char| format!("sha256:{}", of.to_string().repeat(64));
        let list = format!(
            r#"{{"schemaVersion":2,"manifests":[
                {{"digest":"{}","platform":{{"architecture":"amd64","os":"linux"}}}},
                {{"digest":"{}","platform":{{"architecture":"unknown","os":"unknown"}}}},
                {{"digest":"{}","platform":{{"architecture":"arm64","os":"linux","variant":"v8"}}}},
                {{"digest":"sha256:x --privileged","platform":{{"architecture":"s390x","os":"linux"}}}}
            ]}}"#,
            digest('a'),
            digest('b'),
            digest('c')
        );

        assert_eq!(digest_for(&list, "linux/arm64"), Some(digest('c')));
        assert_eq!(digest_for(&list, "linux/arm64/v8"), Some(digest('c')));
        assert_eq!(digest_for(&list, "linux/amd64"), Some(digest('a')));
        assert_eq!(digest_for(&list, "linux/riscv64"), None);
        assert_eq!(digest_for(&list, "linux/s390x"), None);
        assert_eq!(digest_for("[]", "linux/amd64"), None);
    }

    #[test]
    fn each_engine_names_what_it_loaded() {
        let id = "dc8577bfc4d9bd40ddf6ed7069cc13e55d245238e91bbc99079ec443487ddad2";

        assert_eq!(loaded_id(&format!("Loaded image: sha256:{id}\n")).as_deref(), Some(id));
        assert_eq!(
            loaded_id(&format!("Loaded image ID: sha256:{id}\n")).as_deref(),
            Some(id)
        );
        assert_eq!(loaded_id("Loaded image: debian:trixie-slim\n"), None);
    }

    #[tokio::test]
    async fn archives_round_trip() {
        let original: Vec<u8> = (0..3 * CHUNK + 17).map(|i| (i % 251) as u8).collect();

        let mut compressed = Vec::new();
        let size = gzip(&mut original.as_slice(), &mut compressed).await.unwrap();
        assert_eq!(size, compressed.len() as u64);

        let mut restored = Vec::new();
        gunzip(&mut compressed.as_slice(), &mut restored).await.unwrap();
        assert_eq!(restored, original);
    }

    #[test]
    fn repository_archives_lose_their_top_folder() {
        let dir = std::env::temp_dir().join(format!("hub-ops-strip-{}", crate::hex(6)));
        std::fs::create_dir_all(&dir).unwrap();
        let (from, to) = (dir.join("repo.tar.gz"), dir.join("out.tar.gz"));

        let mut builder = tar::Builder::new(GzEncoder::new(File::create(&from).unwrap(), Compression::fast()));
        let mut add = |path: &str, kind: tar::EntryType, data: &[u8]| {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(kind);
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            builder.append_data(&mut header, path, data).unwrap();
        };
        add("egor-blog-abc/", tar::EntryType::Directory, b"");
        add("egor-blog-abc/Containerfile", tar::EntryType::Regular, b"FROM alpine\n");
        add("egor-blog-abc/web/index.html", tar::EntryType::Regular, b"hi");
        builder.into_inner().unwrap().finish().unwrap();

        strip_top_folder(&from, &to).unwrap();

        let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(File::open(&to).unwrap()));
        let paths: Vec<String> = archive
            .entries()
            .unwrap()
            .map(|e| e.unwrap().path().unwrap().display().to_string())
            .collect();
        assert_eq!(paths, ["Containerfile", "web/index.html"]);

        keep_folder(&from, &to, Path::new("web")).unwrap();
        let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(File::open(&to).unwrap()));
        let paths: Vec<String> = archive
            .entries()
            .unwrap()
            .map(|e| e.unwrap().path().unwrap().display().to_string())
            .collect();
        assert_eq!(paths, ["index.html"], "a build context is one folder of the repository");

        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn files_are_put_over_those_of_a_repository_but_never_through_a_link() {
        let dir = std::env::temp_dir().join(format!("hub-ops-overlay-{}", crate::hex(6)));
        std::fs::create_dir_all(&dir).unwrap();
        let (from, to) = (dir.join("repo.tar.gz"), dir.join("out.tar.gz"));
        let mut builder = tar::Builder::new(GzEncoder::new(File::create(&from).unwrap(), Compression::fast()));
        let mut add = |path: &str, mode: u32, data: &[u8]| {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(mode);
            builder.append_data(&mut header, path, data).unwrap();
        };
        add("me-blog-abc/run.sh", 0o755, b"old\n");
        add("me-blog-abc/web/index.html", 0o644, b"hi");
        let mut link = tar::Header::new_gnu();
        link.set_entry_type(tar::EntryType::Symlink);
        link.set_size(0);
        link.set_mode(0o777);
        builder.append_link(&mut link, "me-blog-abc/config", "/etc").unwrap();
        builder.into_inner().unwrap().finish().unwrap();
        let over = |path: &str| overlay(&from, &to, &BTreeMap::from([(PathBuf::from(path), b"new\n".to_vec())]));

        let replaced = over("run.sh").unwrap();
        assert_eq!(replaced, BTreeMap::from([(PathBuf::from("run.sh"), b"old\n".to_vec())]));
        assert!(
            over("web/nginx.conf").unwrap().is_empty(),
            "a new file replaces nothing"
        );
        for path in ["config/passwd", "config", "run.sh/x", "../x", "/etc/passwd", ""] {
            assert!(over(path).is_err(), "{path}");
        }

        over("run.sh").unwrap();
        let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(File::open(&to).unwrap()));
        let found: Vec<(String, u32, String)> = archive
            .entries()
            .unwrap()
            .map(|entry| {
                let mut entry = entry.unwrap();
                let mut text = String::new();
                entry.read_to_string(&mut text).unwrap();
                let path = entry.path().unwrap().display().to_string();
                (path, entry.header().mode().unwrap() & 0o777, text)
            })
            .collect();
        assert_eq!(
            found.iter().map(|(path, _, _)| path.as_str()).collect::<Vec<_>>(),
            ["me-blog-abc/web/index.html", "me-blog-abc/config", "me-blog-abc/run.sh"]
        );
        assert_eq!(found[2], ("me-blog-abc/run.sh".into(), 0o755, "new\n".into()));

        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A gzipped tar of entries by name, kind, link target and data. Names are written as they are,
    /// which `tar` itself would refuse for the bad ones.
    fn tarball(entries: &[(&str, tar::EntryType, &str, &[u8])]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for (name, kind, target, data) in entries {
            let mut header = tar::Header::new_gnu();
            header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
            header.as_old_mut().linkname[..target.len()].copy_from_slice(target.as_bytes());
            header.set_entry_type(*kind);
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder.append(&header, *data).unwrap();
        }

        builder.into_inner().unwrap()
    }

    fn zipped(bytes: &[u8]) -> Vec<u8> {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(bytes).unwrap();
        encoder.finish().unwrap()
    }

    #[test]
    fn a_whole_archive_is_counted_and_a_damaged_one_refused() {
        use tar::EntryType::{Directory, Fifo, Link, Regular, Symlink};

        let good = tarball(&[
            ("./", Directory, "", b""),
            ("./a", Regular, "", b"hello"),
            ("./b", Link, "./a", b""),
            ("./out", Symlink, "/etc/passwd", b""),
            ("./zeros", Regular, "", &[0; 5000]),
        ]);
        let contents = check_reader(zipped(&good).as_slice()).unwrap();
        assert_eq!((contents.files, contents.bytes, contents.special), (2, 5 * 4096, None));
        assert_eq!(
            check_reader(zipped(&[0; 1024]).as_slice()).unwrap(),
            Contents::default()
        );

        let whole = zipped(&good);
        let end = good.len();
        for (what, bytes) in [
            ("a gzip cut short", whole[..whole.len() - 9].to_vec()),
            ("no end marker", zipped(&good[..end - 1024])),
            ("half an end marker", zipped(&good[..end - 512])),
            ("cut in a file of zeros", zipped(&good[..end - 1024 - 5120 + 2048])),
            ("cut in a header", zipped(&good[..700])),
            ("a gzip of something else", zipped(&[7; 4096])),
            ("no gzip", good.clone()),
            ("nothing", Vec::new()),
            ("two in one", [whole.clone(), whole.clone()].concat()),
        ] {
            assert!(check_reader(bytes.as_slice()).is_err(), "{what}");
        }

        for (name, kind, target) in [
            ("../x", Regular, ""),
            ("a/../../x", Regular, ""),
            ("/etc/passwd", Regular, ""),
            ("./x", Link, "/etc/passwd"),
            ("./x", Link, "../passwd"),
        ] {
            let bytes = zipped(&tarball(&[(name, kind, target, b"")]));
            assert!(check_reader(bytes.as_slice()).is_err(), "{name} {target}");
        }
        for kind in [Fifo, tar::EntryType::Char, tar::EntryType::Block] {
            let bytes = zipped(&tarball(&[("./odd", kind, "", b"")]));
            assert_eq!(
                check_reader(bytes.as_slice()).unwrap().special.as_deref(),
                Some("./odd")
            );
        }
    }

    /// Each is all hole, so it takes no room in the archive.
    #[test]
    fn files_that_claim_more_than_there_can_be_never_add_up_to_little() {
        let mut builder = tar::Builder::new(Vec::new());
        for name in ["a", "b"] {
            let mut header = tar::Header::new_gnu();
            header.set_path(name).unwrap();
            header.set_entry_type(tar::EntryType::GNUSparse);
            header.set_size(0);
            let sparse = header.as_gnu_mut().unwrap();
            sparse.set_real_size(1 << 63);
            sparse.sparse[0].set_offset(1 << 63);
            sparse.sparse[0].set_length(0);
            header.set_cksum();
            builder.append(&header, io::empty()).unwrap();
        }
        let archive = zipped(&builder.into_inner().unwrap());

        let contents = check_reader(archive.as_slice()).unwrap();
        assert_eq!((contents.files, contents.bytes), (2, u64::MAX));
    }

    #[test]
    fn a_tar_is_written_and_read_by_its_parts() {
        let path = std::env::temp_dir().join(format!("hub-ops-members-{}", crate::hex(6)));
        let long = format!("volumes/{}.tar.gz", "x".repeat(128));
        let mut bytes = Vec::new();
        for (name, data) in [
            ("manifest.json", vec![b'{'; 600]),
            (&long, vec![1; 512]),
            ("dumps/a", vec![]),
        ] {
            bytes.extend(tar_header(name, data.len() as u64, 1_800_000_000));
            bytes.extend(&data);
            bytes.extend(vec![0; tar_padding(data.len() as u64)]);
        }
        let end = bytes.len();
        bytes.extend(TAR_END);
        let read = |bytes: &[u8]| {
            std::fs::write(&path, bytes).unwrap();
            members(&path)
        };

        let found = read(&bytes).unwrap();
        let names: Vec<(&str, u64)> = found.iter().map(|m| (m.name.as_str(), m.size)).collect();
        assert_eq!(names, [("manifest.json", 600), (long.as_str(), 512), ("dumps/a", 0)]);
        assert_eq!(&bytes[found[1].offset as usize..][..512], [1; 512]);
        assert_eq!(first_member(&path).unwrap().as_ref(), found.first());

        assert!(read(&bytes[..end]).is_err(), "no end");
        assert!(read(&bytes[..end + 512]).is_err(), "half an end");
        assert!(read(&bytes[..700]).is_err(), "cut in a file");
        assert!(
            read(&[bytes.as_slice(), b"more"].concat()).is_err(),
            "something behind it"
        );
        assert!(read(&bytes[..700]).is_err());
        assert_eq!(first_member(&path).unwrap().unwrap().size, 600, "it is still arriving");
        std::fs::write(&path, &bytes[..100]).unwrap();
        assert_eq!(first_member(&path).unwrap(), None);
        let link = tarball(&[("manifest.json", tar::EntryType::Symlink, "/etc/passwd", b"")]);
        assert!(read(&link).is_err());
        assert!(room_at(&path).unwrap() > 0);

        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn an_archive_can_be_part_of_a_larger_file() {
        let path = std::env::temp_dir().join(format!("hub-ops-part-{}", crate::hex(6)));
        let archive = zipped(&tarball(&[("./a", tar::EntryType::Regular, "", b"hello")]));
        std::fs::write(&path, [b"before".as_slice(), &archive, b"after"].concat()).unwrap();
        let size = archive.len() as u64;

        assert_eq!(check_part(&path, 6, size).unwrap().files, 1);
        assert!(check_part(&path, 6, size + 1).is_err());
        assert!(check_part(&path, 6, size - 1).is_err());

        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_tar_on_a_volume_is_found_by_its_label() {
        for export in [true, false] {
            let args = tar_in_a_helper("wiki_data", export, "rizzy-hub-work-1");
            let has = |pair: [&str; 2]| args.windows(2).any(|two| two == pair);
            assert!(has(["--label", "rizzy.helper=wiki_data"]), "{args:?}");
            assert!(has(["--name", "rizzy-hub-work-1"]), "{args:?}");
            let options = args.iter().position(|arg| arg == HELPER_IMAGE);
            assert!(options > args.iter().position(|arg| arg == "--label"), "{args:?}");
        }
    }

    /// An engine that has one volume, with these labels.
    #[tokio::test]
    async fn only_the_hubs_own_copy_of_a_repository_is_replaced() {
        use std::os::unix::fs::PermissionsExt;

        const ENGINE: &str = r#"#!/bin/sh
here=$(dirname "$0")
echo "$*" >>"$here/calls"
case "$*" in
    "volume inspect --format"*) echo /volumes/source ;;
    "volume inspect"*) cat "$here/volume" ;;
    *--extract*) cat >/dev/null ;;
esac
"#;
        let dir = std::env::temp_dir().join(format!("hub-ops-source-{}", crate::hex(6)));
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("podman");
        std::fs::write(&program, ENGINE).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let archive = dir.join("repo.tar.gz");
        std::fs::write(
            &archive,
            zipped(&tarball(&[("top/a", tar::EntryType::Regular, "", b"a")])),
        )
        .unwrap();
        let podman = Containers::local_through(program);
        let built = "services:\n  web:\n    build: .\n";
        let mounted = "    volumes: ['mine:/data']\nvolumes:\n  mine: { external: true, name: wiki-1-source }\n";

        for (labels, more, is_replaced) in [
            ("{}", "", false),
            (r#"{"rizzy.stack":"other-1"}"#, "", false),
            (r#"{"rizzy.stack":"wiki-1"}"#, "", true),
            (r#"{"rizzy.stack":"wiki-1","rizzy.source":"true"}"#, "", true),
            (r#"{"rizzy.source":"true"}"#, mounted, false),
        ] {
            let volume = format!(r#"[{{"Name":"wiki-1-source","Driver":"local","Labels":{labels}}}]"#);
            std::fs::write(dir.join("volume"), volume).unwrap();
            std::fs::write(dir.join("calls"), "").unwrap();
            let mut stack = crate::Stack::parse("wiki-1", &format!("{built}{more}"), &BTreeMap::new()).unwrap();

            let prepared = podman.prepare_builds(&mut stack, "", &archive).await;

            let calls = std::fs::read_to_string(dir.join("calls")).unwrap();
            assert_eq!(calls.contains("volume rm"), is_replaced, "{labels}: {calls}");
            match prepared {
                Ok(_) => assert!(is_replaced, "{labels}"),
                Err(error) => {
                    assert!(!is_replaced, "{labels}: {error}");
                    assert!(
                        error.to_string().contains("wiki-1-source was not made by the hub"),
                        "{error}"
                    );
                }
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Here with this machine's own tools, and an `rm` that can't delete the old files.
    #[test]
    fn a_swap_says_when_the_old_files_stay() {
        for (rm, stays) in [("", false), ("rm() { [ $# = 4 ] && command rm \"$@\"; }\n", true)] {
            let volume = std::env::temp_dir().join(format!("hub-ops-swap-{}", crate::hex(6)));
            std::fs::create_dir_all(volume.join(".rizzy-restore")).unwrap();
            std::fs::write(volume.join("a"), "before").unwrap();
            std::fs::write(volume.join(".rizzy-restore/a"), "restored").unwrap();
            let script = format!("{rm}{}", SWAP.replace("/volume", &volume.display().to_string()));

            let output = std::process::Command::new("sh").args(["-c", &script]).output().unwrap();

            assert!(output.status.success(), "{output:?}");
            assert_eq!(output.stdout.trim_ascii() == b"left", stays, "{output:?}");
            assert_eq!(std::fs::read_to_string(volume.join("a")).unwrap(), "restored");
            assert_eq!(volume.join(".rizzy-old/a").exists(), stays);
            std::fs::remove_dir_all(volume).unwrap();
        }
    }

    #[tokio::test]
    async fn a_truncated_archive_is_refused() {
        let original = vec![7u8; 4 * CHUNK];
        let mut compressed = Vec::new();
        gzip(&mut original.as_slice(), &mut compressed).await.unwrap();
        compressed.truncate(compressed.len() / 2);

        let mut restored = Vec::new();
        assert!(gunzip(&mut compressed.as_slice(), &mut restored).await.is_err());
    }
}
