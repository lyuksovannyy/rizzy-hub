//! One-click S3: a single-node Garage server installed as a rootless Podman Quadlet.
//!
//! Garage is used because it is a small, actively maintained, self-hosting-first S3 server;
//! MinIO's community edition stopped shipping images and went into maintenance mode.

use std::net::Ipv4Addr;
use std::time::Duration;

use crate::{OpsError, Result, SshTarget, hex};

pub const SCRIPT: &str = include_str!("../scripts/garage.sh");
pub const REMOVE_SCRIPT: &str = include_str!("../scripts/garage-remove.sh");
pub const IMAGE: &str = "docker.io/dxflrs/garage:v2.6.0";
pub const REGION: &str = "garage";

/// Pulling the image on a slow link is the long part...
const TIMEOUT: Duration = Duration::from_secs(600);
const REMOVE_TIMEOUT: Duration = Duration::from_secs(120);

/// A Garage instance to install, with credentials generated here and never reused.
#[derive(Debug, Clone)]
pub struct Garage {
    pub name: String,
    pub port: u16,
    pub bucket: String,
    /// The only address the S3 port listens on, such as the server's WireGuard address...
    pub bind: Option<Ipv4Addr>,
    pub access_key: String,
    pub secret_key: String,
    rpc_secret: String,
}

impl Garage {
    pub fn new(name: &str, port: u16, bucket: &str, bind: Option<Ipv4Addr>) -> Result<Self> {
        if !is_valid_instance_name(name) {
            return Err(OpsError::Invalid {
                what: "S3 name",
                value: name.into(),
            });
        }
        if !is_valid_bucket(bucket) {
            return Err(OpsError::Invalid {
                what: "bucket",
                value: bucket.into(),
            });
        }
        if port < 1024 {
            return Err(OpsError::Invalid {
                what: "port",
                value: port.to_string(),
            });
        }

        Ok(Self {
            name: name.into(),
            port,
            bucket: bucket.into(),
            bind,
            access_key: format!("GK{}", hex(12)),
            secret_key: hex(32),
            rpc_secret: hex(32),
        })
    }

    pub async fn install(&self, ssh: &SshTarget) -> Result<String> {
        let port = self.port.to_string();
        let bind = self.bind.map(|ip| ip.to_string()).unwrap_or_default();
        let args = [
            self.name.as_str(),
            &port,
            &bind,
            &self.bucket,
            &self.access_key,
            &self.secret_key,
            &self.rpc_secret,
            IMAGE,
        ];

        ssh.run_script_with(SCRIPT, &args, TIMEOUT).await
    }
}

/// Stops and removes the Garage installed with `access_key`: its name in the hub can change, the
/// key can't without the Garage losing it. Answers with the directory its files stay in, unless
/// `delete_data` takes them too.
pub async fn uninstall(ssh: &SshTarget, access_key: &str, delete_data: bool) -> Result<Option<String>> {
    let data = if delete_data { "delete" } else { "keep" };
    let output = ssh
        .run_script_with(REMOVE_SCRIPT, &[access_key, data], REMOVE_TIMEOUT)
        .await?;

    Ok((!delete_data).then(|| output.trim().to_owned()))
}

/// Lowercase letters, digits and dashes: it becomes a directory, a unit and a container name.
pub fn is_valid_instance_name(name: &str) -> bool {
    let mut chars = name.chars();

    matches!(chars.next(), Some(c) if c.is_ascii_lowercase() || c.is_ascii_digit())
        && name.len() <= 32
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// S3 bucket naming rules, minus the dotted forms nobody needs here.
pub fn is_valid_bucket(bucket: &str) -> bool {
    (3..=63).contains(&bucket.len())
        && bucket
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !bucket.starts_with('-')
        && !bucket.ends_with('-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_match_garages_key_format() {
        let garage = Garage::new("backups", 3900, "backups", None).unwrap();

        assert!(garage.access_key.starts_with("GK"));
        assert_eq!(garage.access_key.len(), 26);
        assert_eq!(garage.secret_key.len(), 64);
        assert_ne!(garage.secret_key, garage.rpc_secret);
    }

    /// Runs the removal in a home of its own, with a `podman` and a `systemctl` that note what they
    /// are asked.
    async fn remove(home: &std::path::Path, key: &str, data: &str) -> std::process::Output {
        tokio::process::Command::new("sh")
            .args(["-c", REMOVE_SCRIPT, "sh", key, data])
            .env("HOME", home)
            .env("PATH", format!("{}:/usr/bin:/bin", home.join("bin").display()))
            .output()
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn only_the_garage_with_the_key_is_removed() {
        use std::fs;
        use std::os::unix::fs::PermissionsExt;

        let home = std::env::temp_dir().join(format!("rizzy-garage-{}", crate::hex(6)));
        let units = home.join(".config/containers/systemd");
        let s3 = home.join(".local/share/rizzy-hub/s3");
        fs::create_dir_all(home.join("bin")).unwrap();
        fs::create_dir_all(&units).unwrap();
        for program in ["podman", "systemctl"] {
            let path = home.join("bin").join(program);
            fs::write(&path, format!("#!/bin/sh\necho {program} \"$@\" >> \"$HOME/calls\"\n")).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let install = |name: &str, key: &str| {
            fs::create_dir_all(s3.join(name).join("data")).unwrap();
            fs::write(s3.join(name).join("data/object"), "backup").unwrap();
            fs::write(
                s3.join(name).join("garage.env"),
                format!("GARAGE_DEFAULT_ACCESS_KEY={key}\n"),
            )
            .unwrap();
            fs::write(units.join(format!("rizzy-s3-{name}.container")), "").unwrap();
        };
        install("s3", "GK1");
        install("other", "GK12");

        assert!(!remove(&home, "GK", "delete").await.status.success(), "part of a key");
        assert!(!home.join("calls").exists());

        let kept = remove(&home, "GK1", "keep").await;
        let kept = String::from_utf8(kept.stdout).unwrap();
        assert_eq!(
            fs::read_to_string(std::path::Path::new(kept.trim()).join("data/object")).unwrap(),
            "backup"
        );
        assert!(!s3.join("s3").exists(), "the name is free again");
        assert!(!units.join("rizzy-s3-s3.container").exists());
        assert!(s3.join("other/data/object").exists());
        assert!(units.join("rizzy-s3-other.container").exists());
        let calls = fs::read_to_string(home.join("calls")).unwrap();
        assert!(calls.contains("systemctl --user stop rizzy-s3-s3.service"), "{calls}");
        assert!(calls.contains("podman rm --force rizzy-s3-s3"), "{calls}");
        assert!(!calls.contains("other"), "{calls}");

        install("s3", "GK2");
        assert!(remove(&home, "GK2", "delete").await.status.success());
        assert!(!s3.join("s3").exists());
        assert!(std::path::Path::new(kept.trim()).exists(), "kept files stay");

        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn names_that_could_escape_the_script_are_refused() {
        assert!(Garage::new("s3-1", 3900, "backups", None).is_ok());
        assert!(Garage::new("../x", 3900, "backups", None).is_err());
        assert!(Garage::new("a b", 3900, "backups", None).is_err());
        assert!(Garage::new("-x", 3900, "backups", None).is_err());
        assert!(Garage::new("s3", 3900, "Backups", None).is_err());
        assert!(Garage::new("s3", 3900, "b'; rm", None).is_err());
        assert!(Garage::new("s3", 80, "backups", None).is_err());
    }
}
