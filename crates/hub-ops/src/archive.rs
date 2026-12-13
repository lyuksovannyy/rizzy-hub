//! Volume archives: `podman volume export` gzipped into a file on this machine, and the way back.
//!
//! Archives land on the hub's disk first so a service is stopped only for as long as its
//! volumes take to copy, never for as long as a slow S3 upload takes.

use std::io::Write;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use flate2::Compression;
use flate2::write::{GzDecoder, GzEncoder};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::podman::check_name;
use crate::{OpsError, Podman, Result};

const CHUNK: usize = 1024 * 1024;

/// Copying a large volume over a slow link is the long part...
const TIMEOUT: Duration = Duration::from_secs(4 * 60 * 60);

impl Podman {
    /// Writes the volume's contents to `path` as a gzipped tar and returns the archive's size.
    pub async fn export_volume(&self, volume: &str, path: &Path) -> Result<u64> {
        check_name(volume)?;
        let mut command = self.command(&["volume", "export", volume])?;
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
            })?;
        let output = child.wait_with_output().await?;
        if !output.status.success() {
            return Err(failed("podman volume export", &output.stderr));
        }

        copied.map_err(OpsError::from)
    }

    /// Replaces the volume with the archive at `path`: it is removed, created empty, then filled,
    /// so no file from before the restore survives it. No container may be using the volume.
    pub async fn import_volume(&self, volume: &str, stack: &str, path: &Path) -> Result<()> {
        check_name(volume)?;
        check_name(stack)?;
        let label = format!("{}={stack}", crate::compose::STACK_LABEL);

        self.run(&["volume", "rm", "--force", volume]).await?;
        self.run(&["volume", "create", "--label", &label, volume]).await?;

        let mut command = self.command(&["volume", "import", volume, "-"])?;
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());

        let mut child = command.spawn().map_err(|source| self.spawn_error(source))?;
        let mut stdin = child.stdin.take().expect("stdin is piped");
        let mut file = tokio::fs::File::open(path).await?;

        let copied = tokio::time::timeout(TIMEOUT, gunzip(&mut file, &mut stdin))
            .await
            .map_err(|_| OpsError::TimedOut {
                program: "podman volume import".into(),
            })?;
        drop(stdin);
        let output = child.wait_with_output().await?;
        if !output.status.success() {
            return Err(failed("podman volume import", &output.stderr));
        }

        copied.map(drop).map_err(OpsError::from)
    }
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
