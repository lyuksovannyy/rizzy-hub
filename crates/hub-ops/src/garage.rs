//! One-click S3: a single-node Garage server installed as a rootless Podman Quadlet.
//!
//! Garage is used because it is a small, actively maintained, self-hosting-first S3 server;
//! MinIO's community edition stopped shipping images and went into maintenance mode.

use std::net::Ipv4Addr;
use std::time::Duration;

use crate::{OpsError, Result, SshTarget};

pub const SCRIPT: &str = include_str!("../scripts/garage.sh");
pub const IMAGE: &str = "docker.io/dxflrs/garage:v2.6.0";
pub const REGION: &str = "garage";

/// Pulling the image on a slow link is the long part...
const TIMEOUT: Duration = Duration::from_secs(600);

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

fn hex(len: usize) -> String {
    let mut bytes = vec![0u8; len];
    getrandom::fill(&mut bytes).expect("the OS random source is available");

    bytes.iter().map(|b| format!("{b:02x}")).collect()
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
