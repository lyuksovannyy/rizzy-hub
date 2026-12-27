//! Volume archives: `podman volume export` gzipped into a file on this machine, and the way back.
//! Also how a repository reaches the machine that builds its images: as a volume.
//!
//! Archives land on the hub's disk first so a service is stopped only for as long as its
//! volumes take to copy, never for as long as a slow S3 upload takes.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use flate2::Compression;
use flate2::write::{GzDecoder, GzEncoder};
use serde::Deserialize;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::Mutex;

use crate::containers::{bare_id, check_name};
use crate::{Containers, OpsError, Result, Runtime};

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

    /// `podman volume export|import` on a Podman server; a throwaway `tar` container with
    /// Docker and on the hub's own machine. Either way the tar streams over stdout or stdin.
    fn volume_tar(&self, volume: &str, export: bool) -> Result<tokio::process::Command> {
        if !self.is_local() && self.runtime() == Runtime::Podman {
            return match export {
                true => self.command(&["volume", "export", volume]),
                false => self.command(&["volume", "import", volume, "-"]),
            };
        }
        let mount = format!("{volume}:/volume{}", if export { ":ro" } else { "" });
        let mut args = vec![
            "run",
            "--rm",
            "--interactive",
            "--quiet",
            "--network=none",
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
            ["--create", "--file", "-", "."].as_slice()
        } else {
            ["--extract", "--file", "-"].as_slice()
        });
        self.command(&args)
    }

    /// Writes the volume's contents to `path` as a gzipped tar and returns the archive's size.
    pub async fn export_volume(&self, volume: &str, path: &Path) -> Result<u64> {
        check_name(volume)?;
        let mut command = self.volume_tar(volume, true)?;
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

        self.run(&["volume", "rm", "--force", volume]).await?;
        self.run(&["volume", "create", "--label", &label, volume]).await?;

        let mut command = self.volume_tar(volume, false)?;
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

impl Containers {
    /// Copies a repository archive from GitHub or Forgejo into `volume`, without the single
    /// top folder those archives wrap everything in, and returns where the volume's files are
    /// on the machine, for `podman build` to use as its context.
    pub async fn import_source(&self, volume: &str, stack: &str, archive: &Path) -> Result<String> {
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

impl Containers {
    /// Gets a service's images built on its machine from the repository archive the hub
    /// downloaded, and returns what the builds printed. Podman builds later, as steps of the
    /// deploy, from a copy of the repository in a volume; Docker builds here, each context
    /// streamed to its daemon.
    pub async fn prepare_builds(&self, stack: &mut crate::Stack, compose_dir: &str, archive: &Path) -> Result<String> {
        if self.runtime() == Runtime::Podman {
            let root = self.import_source(&stack.source_volume(), &stack.name, archive).await?;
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
