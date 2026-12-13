//! Sealed bundles: a gzipped tar encrypted with age to a recovery key's public half.
//!
//! The hub only ever holds the public half, so it can seal a backup of itself every night but
//! can't open one: a stolen hub or a leaked bucket gives away nothing without the recovery key.
//! A bundle opens with the hub's own restore command, or by hand with the `age` tool:
//! `age -d -i recovery-key.txt hub-….tar.gz.age | tar xz`.

use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use age::secrecy::ExposeSecret;
use age::x25519::{Identity, Recipient};
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;

use crate::{OpsError, Result};

/// A new recovery key: the secret goes to the owner once, the recipient stays on the hub.
pub struct RecoveryKey {
    pub secret: String,
    pub recipient: String,
}

pub fn generate_recovery_key() -> RecoveryKey {
    let identity = Identity::generate();

    RecoveryKey {
        secret: identity.to_string().expose_secret().to_owned(),
        recipient: identity.to_public().to_string(),
    }
}

pub fn is_valid_recipient(recipient: &str) -> bool {
    recipient.parse::<Recipient>().is_ok()
}

/// One thing to put in a bundle: a file or a whole directory, stored under `name`.
pub struct Entry<'a> {
    pub name: &'a str,
    pub path: &'a Path,
}

/// Writes the entries to `out` as an encrypted, gzipped tar and returns its size. Paths in
/// `skip` are left out, so a directory can hold its own scratch space.
pub fn seal(entries: &[Entry], skip: &[PathBuf], recipient: &str, out: &Path) -> Result<u64> {
    let recipient: Recipient = recipient.parse().map_err(|_| invalid("recovery key", recipient))?;
    let encryptor = age::Encryptor::with_recipients(std::iter::once(&recipient as &dyn age::Recipient))
        .map_err(|error| crypt(error.to_string()))?;

    let file = BufWriter::new(File::create(out)?);
    let encrypted = encryptor.wrap_output(file)?;
    let mut tar = tar::Builder::new(GzEncoder::new(encrypted, Compression::default()));
    tar.follow_symlinks(false);

    for entry in entries {
        append(&mut tar, entry.name.as_ref(), entry.path, skip)?;
    }

    tar.into_inner()?.finish()?.finish()?.flush()?;
    Ok(std::fs::metadata(out)?.len())
}

/// Decrypts and unpacks a bundle into `into`. A wrong key or a damaged file is an error before
/// anything is written; the tar reader refuses paths that would leave `into`.
pub fn open(sealed: &Path, secret: &str, into: &Path) -> Result<()> {
    let identity: Identity = secret
        .trim()
        .parse()
        .map_err(|_| crypt("that is not an age recovery key".into()))?;
    let decryptor = age::Decryptor::new(BufReader::new(File::open(sealed)?)).map_err(|e| crypt(e.to_string()))?;
    let reader = decryptor
        .decrypt(std::iter::once(&identity as &dyn age::Identity))
        .map_err(|error| crypt(error.to_string()))?;

    std::fs::create_dir_all(into)?;
    let mut archive = tar::Archive::new(GzDecoder::new(reader));
    archive.set_preserve_permissions(true);
    archive.unpack(into)?;

    Ok(())
}

/// Reads one small file out of an opened bundle.
pub fn read_entry(dir: &Path, name: &str) -> Result<String> {
    let mut text = String::new();
    File::open(dir.join(name))?.read_to_string(&mut text)?;

    Ok(text)
}

fn append<W: Write>(tar: &mut tar::Builder<W>, name: &Path, path: &Path, skip: &[PathBuf]) -> Result<()> {
    if skip.iter().any(|s| s == path) {
        return Ok(());
    }
    let meta = std::fs::symlink_metadata(path)?;

    if meta.is_dir() {
        tar.append_dir(name, path)?;
        let mut children: Vec<_> = std::fs::read_dir(path)?.collect::<std::io::Result<_>>()?;
        children.sort_by_key(|child| child.file_name());
        for child in children {
            append(tar, &name.join(child.file_name()), &child.path(), skip)?;
        }
    } else if meta.is_file() {
        tar.append_path_with_name(path, name)?;
    }

    Ok(())
}

fn invalid(what: &'static str, value: &str) -> OpsError {
    OpsError::Invalid {
        what,
        value: value.to_owned(),
    }
}

fn crypt(stderr: String) -> OpsError {
    OpsError::Failed {
        program: "age".into(),
        stderr,
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rizzy-bundle-{name}-{}", crate::hex(4)));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_bundle_opens_only_with_its_recovery_key_and_keeps_file_modes() {
        let root = scratch("roundtrip");
        let data = root.join("data");
        std::fs::create_dir_all(data.join("ssh")).unwrap();
        std::fs::create_dir_all(data.join("backups/7")).unwrap();
        std::fs::write(data.join("ssh/server-1"), "private key").unwrap();
        std::fs::set_permissions(data.join("ssh/server-1"), std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::write(data.join("backups/7/big.tar.gz"), "scratch").unwrap();
        std::fs::write(root.join("app.key"), "base64:abc").unwrap();

        let key = generate_recovery_key();
        assert!(key.secret.starts_with("AGE-SECRET-KEY-1"));
        assert!(is_valid_recipient(&key.recipient));
        let sealed = root.join("hub.tar.gz.age");
        let size = seal(
            &[
                Entry {
                    name: "app.key",
                    path: &root.join("app.key"),
                },
                Entry {
                    name: "data",
                    path: &data,
                },
            ],
            &[data.join("backups")],
            &key.recipient,
            &sealed,
        )
        .unwrap();
        assert!(size > 0);
        assert!(!std::fs::read(&sealed).unwrap().windows(11).any(|w| w == b"private key"));

        let other = generate_recovery_key();
        assert!(open(&sealed, &other.secret, &root.join("wrong")).is_err());

        let out = root.join("out");
        open(&sealed, &key.secret, &out).unwrap();
        assert_eq!(read_entry(&out, "app.key").unwrap(), "base64:abc");
        assert_eq!(read_entry(&out, "data/ssh/server-1").unwrap(), "private key");
        let mode = std::fs::metadata(out.join("data/ssh/server-1"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        assert!(!out.join("data/backups").exists());

        std::fs::remove_dir_all(root).unwrap();
    }
}
