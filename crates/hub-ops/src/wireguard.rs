//! The hub's WireGuard network: one gateway with an open UDP port, every other server dialing
//! out to it. Each server keeps one stable address in [`SUBNET`] for its whole life, so apps
//! address each other by that address and a machine's real IP lives in one place only.
//!
//! The hub holds every private key and pushes complete configs to a root-owned helper,
//! `rizzy-wg`, which is the only command the hub's SSH user may run with sudo.

use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use x25519_dalek::{PublicKey, StaticSecret};

use crate::{OpsError, Result, SshTarget};

pub const SUBNET: Ipv4Addr = Ipv4Addr::new(10, 213, 7, 0);
pub const PREFIX: u8 = 24;
pub const LISTEN_PORT: u16 = 51820;
pub const HELPER: &str = "/usr/local/sbin/rizzy-wg";
pub const BOOTSTRAP_PATH: &str = ".local/share/rizzy-hub/wireguard-bootstrap.sh";

const HELPER_SCRIPT: &str = include_str!("../scripts/wireguard-helper.sh");
const BOOTSTRAP_SCRIPT: &str = include_str!("../scripts/wireguard-bootstrap.sh");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyPair {
    pub private: String,
    pub public: String,
}

impl KeyPair {
    pub fn generate() -> Self {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).expect("the OS random source is available");

        Self::from_bytes(clamp(bytes))
    }

    pub fn from_private(private: &str) -> Result<Self> {
        let bytes: [u8; 32] = STANDARD
            .decode(private.trim())
            .ok()
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or_else(|| OpsError::Invalid {
                what: "WireGuard private key",
                value: "(hidden)".into(),
            })?;

        Ok(Self::from_bytes(bytes))
    }

    /// Writes the private key readable by the hub only, or reads the one already there...
    pub async fn load_or_create(path: &Path) -> Result<Self> {
        if path.exists() {
            return Self::from_private(&tokio::fs::read_to_string(path).await?);
        }

        if let Some(dir) = path.parent() {
            tokio::fs::create_dir_all(dir).await?;
        }
        let pair = Self::generate();
        write_private(path, &pair.private).await?;

        Ok(pair)
    }

    fn from_bytes(bytes: [u8; 32]) -> Self {
        let secret = StaticSecret::from(bytes);
        let public = PublicKey::from(&secret);

        Self {
            private: STANDARD.encode(bytes),
            public: STANDARD.encode(public.as_bytes()),
        }
    }
}

/// The lowest free host address in the subnet.
pub fn allocate(taken: &[Ipv4Addr]) -> Option<Ipv4Addr> {
    let [a, b, c, _] = SUBNET.octets();

    (1..=254)
        .map(|host| Ipv4Addr::new(a, b, c, host))
        .find(|address| !taken.contains(address))
}

/// `host`, `host:port`, `1.2.3.4`, `[::1]:port` or a bare IPv6 address, with the default port
/// added when missing.
pub fn endpoint(value: &str) -> Result<String> {
    let value = value.trim();
    let invalid = || OpsError::Invalid {
        what: "endpoint",
        value: value.to_owned(),
    };

    if let Ok(address) = value.parse::<SocketAddr>() {
        return Ok(address.to_string());
    }
    if let Ok(ip) = value.parse::<IpAddr>() {
        return Ok(SocketAddr::new(ip, LISTEN_PORT).to_string());
    }

    let (host, port) = match value.rsplit_once(':') {
        Some((host, port)) => (host, port.parse::<u16>().map_err(|_| invalid())?),
        None => (value, LISTEN_PORT),
    };
    let host_ok = !host.is_empty()
        && !host.starts_with(['-', '.'])
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'));
    if !host_ok || port == 0 {
        return Err(invalid());
    }

    Ok(format!("{host}:{port}"))
}

pub struct Peer<'a> {
    pub name: &'a str,
    pub public_key: &'a str,
    pub address: Ipv4Addr,
}

pub struct Gateway<'a> {
    pub public_key: &'a str,
    pub endpoint: &'a str,
}

/// The gateway listens, and routes each peer's address to that peer.
pub fn gateway_config(keys: &KeyPair, address: Ipv4Addr, peers: &[Peer]) -> String {
    let mut config = interface(keys, address);
    writeln!(config, "ListenPort = {LISTEN_PORT}").unwrap();

    for peer in peers {
        write!(
            config,
            "\n# {}\n[Peer]\nPublicKey = {}\nAllowedIPs = {}/32\n",
            comment(peer.name),
            peer.public_key,
            peer.address
        )
        .unwrap();
    }

    config
}

/// Every other server dials the gateway and sends the whole subnet through it.
pub fn spoke_config(keys: &KeyPair, address: Ipv4Addr, gateway: &Gateway) -> String {
    let mut config = interface(keys, address);
    write!(
        config,
        "\n[Peer]\nPublicKey = {}\nEndpoint = {}\nAllowedIPs = {SUBNET}/{PREFIX}\nPersistentKeepalive = 25\n",
        gateway.public_key, gateway.endpoint
    )
    .unwrap();

    config
}

/// The one-time root script, with the helper inside it.
pub fn bootstrap_script() -> String {
    BOOTSTRAP_SCRIPT.replace("@HELPER@", HELPER_SCRIPT.trim_end())
}

pub fn helper_script() -> &'static str {
    HELPER_SCRIPT
}

/// The command a person runs once on the server when the hub's user has no passwordless sudo.
pub fn bootstrap_command(user: &str) -> String {
    format!("sudo sh ~/{BOOTSTRAP_PATH} {user}")
}

pub enum Install {
    Installed(String),
    NeedsRoot { command: String, reason: String },
}

pub async fn is_installed(ssh: &SshTarget) -> bool {
    ssh.run_with_input(&["sudo", "-n", HELPER, "status"], "").await.is_ok()
}

/// Whether the installed helper knows the proxy's `ports` commands; older ones need the
/// bootstrap run again.
pub async fn helper_opens_ports(ssh: &SshTarget) -> bool {
    ssh.run_with_input(&["sudo", "-n", HELPER, "ports-check"], "")
        .await
        .is_ok()
}

/// Whether the installed helper lets the proxy bind port 53 for its DNS server; older ones
/// need the bootstrap run again.
pub async fn helper_answers_dns(ssh: &SshTarget) -> bool {
    ssh.run_with_input(&["sudo", "-n", HELPER, "dns-check"], "")
        .await
        .is_ok()
}

/// Whether the installed helper lets the proxy bind ports below 80 other than 53, such as 25
/// for forwarded mail; older ones need the bootstrap run again.
pub async fn helper_binds_low_ports(ssh: &SshTarget) -> bool {
    ssh.run_with_input(&["sudo", "-n", HELPER, "low-ports-check"], "")
        .await
        .is_ok()
}

/// Copies the bootstrap script to the server, then runs it if the user has passwordless sudo.
pub async fn install(ssh: &SshTarget) -> Result<Install> {
    let upload = format!("mkdir -p \"$(dirname \"$HOME/{BOOTSTRAP_PATH}\")\" && cat > \"$HOME/{BOOTSTRAP_PATH}\"");
    ssh.run_with_input(&["sh", "-c", &upload], &bootstrap_script()).await?;

    let run = format!("exec sudo -n sh \"$HOME/{BOOTSTRAP_PATH}\" \"$(id -un)\"");
    match ssh.run_with_input(&["sh", "-c", &run], "").await {
        Ok(output) => Ok(Install::Installed(output.trim().to_owned())),
        Err(error) => Ok(Install::NeedsRoot {
            command: bootstrap_command(&ssh.user),
            reason: error.to_string(),
        }),
    }
}

pub async fn apply(ssh: &SshTarget, config: &str) -> Result<String> {
    let output = ssh.run_with_input(&["sudo", "-n", HELPER, "apply"], config).await?;

    Ok(output.trim().to_owned())
}

pub async fn remove(ssh: &SshTarget) -> Result<String> {
    let output = ssh.run_with_input(&["sudo", "-n", HELPER, "down"], "").await?;

    Ok(output.trim().to_owned())
}

fn interface(keys: &KeyPair, address: Ipv4Addr) -> String {
    format!(
        "# Managed by Rizzy Hub; changes here are overwritten.\n[Interface]\nAddress = {address}/{PREFIX}\nPrivateKey = {}\n",
        keys.private
    )
}

fn comment(name: &str) -> String {
    name.chars().filter(|c| !c.is_control()).collect()
}

fn clamp(mut bytes: [u8; 32]) -> [u8; 32] {
    bytes[0] &= 248;
    bytes[31] &= 127;
    bytes[31] |= 64;
    bytes
}

async fn write_private(path: &Path, key: &str) -> Result<()> {
    use std::os::unix::fs::OpenOptionsExt;

    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true).mode(0o600);
    let path = path.to_owned();
    let key = key.to_owned();

    tokio::task::spawn_blocking(move || {
        use std::io::Write;
        options.open(&path)?.write_all(key.as_bytes())
    })
    .await
    .expect("the key writer does not panic")?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::process::Stdio;

    use tokio::io::AsyncWriteExt;
    use tokio::process::Command;

    use super::*;

    #[test]
    fn public_keys_match_rfc_7748() {
        let alice = KeyPair::from_private("dwdtCnMYpX08FsFyUbJmRd9ML4frwJkqsXf7pR25LCo=").unwrap();

        assert_eq!(alice.public, "hSDwCYkwp1R0i33ctD73Wg2/Og0mOBr066SpjqqbTmo=");
    }

    #[test]
    fn generated_keys_are_clamped_and_distinct() {
        let first = KeyPair::generate();
        let bytes = STANDARD.decode(&first.private).unwrap();

        assert_eq!(bytes[0] & 7, 0);
        assert_eq!(bytes[31] & 0xc0, 0x40);
        assert_ne!(first, KeyPair::generate());
        assert!(KeyPair::from_private("not a key").is_err());
    }

    #[test]
    fn addresses_fill_the_lowest_gap() {
        let taken = [Ipv4Addr::new(10, 213, 7, 1), Ipv4Addr::new(10, 213, 7, 3)];

        assert_eq!(allocate(&[]), Some(Ipv4Addr::new(10, 213, 7, 1)));
        assert_eq!(allocate(&taken), Some(Ipv4Addr::new(10, 213, 7, 2)));
    }

    #[test]
    fn endpoints_get_the_default_port() {
        assert_eq!(endpoint("vps.example.com").unwrap(), "vps.example.com:51820");
        assert_eq!(endpoint("203.0.113.9:4500").unwrap(), "203.0.113.9:4500");
        assert_eq!(endpoint("2001:db8::1").unwrap(), "[2001:db8::1]:51820");
        assert!(endpoint("-oProxy").is_err());
        assert!(endpoint("a b").is_err());
        assert!(endpoint("host:0").is_err());
    }

    #[test]
    fn configs_route_through_the_gateway() {
        let keys = KeyPair::generate();
        let gateway = gateway_config(
            &keys,
            Ipv4Addr::new(10, 213, 7, 1),
            &[Peer {
                name: "nas\nPostUp = x",
                public_key: "abc=",
                address: Ipv4Addr::new(10, 213, 7, 2),
            }],
        );
        let spoke = spoke_config(
            &keys,
            Ipv4Addr::new(10, 213, 7, 2),
            &Gateway {
                public_key: "def=",
                endpoint: "vps.example.com:51820",
            },
        );

        assert!(gateway.contains("ListenPort = 51820\n"));
        assert!(gateway.contains("AllowedIPs = 10.213.7.2/32\n"));
        assert!(!gateway.contains("\nPostUp"));
        assert!(spoke.contains("AllowedIPs = 10.213.7.0/24\n"));
        assert!(spoke.contains("Endpoint = vps.example.com:51820\n"));
        assert!(!spoke.contains("ListenPort"));
    }

    #[test]
    fn the_bootstrap_embeds_the_helper() {
        let script = bootstrap_script();

        assert!(!script.contains("@HELPER@"));
        assert!(
            script
                .contains("rizzy-wg check|apply|status|down|ports|ports-check|ports-restore|dns-check|low-ports-check")
        );
        assert!(!HELPER_SCRIPT.contains("RIZZY_WG_HELPER"));
    }

    async fn helper_check(config: &str) -> bool {
        let mut child = Command::new("sh")
            .arg("-c")
            .arg(HELPER_SCRIPT)
            .arg("rizzy-wg")
            .arg("check")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(config.as_bytes()).await.unwrap();

        child.wait().await.unwrap().success()
    }

    #[tokio::test]
    async fn the_helper_accepts_hub_configs_and_refuses_hooks() {
        let keys = KeyPair::generate();
        let spoke = spoke_config(
            &keys,
            Ipv4Addr::new(10, 213, 7, 2),
            &Gateway {
                public_key: &keys.public,
                endpoint: "[2001:db8::1]:51820",
            },
        );
        let gateway = gateway_config(&keys, Ipv4Addr::new(10, 213, 7, 1), &[]);

        assert!(helper_check(&spoke).await);
        assert!(helper_check(&gateway).await);
        assert!(!helper_check(&format!("{spoke}PostUp = touch /tmp/owned\n")).await);
        assert!(!helper_check(&format!("{spoke}Table = off\n")).await);
        assert!(!helper_check(&format!("{spoke}Endpoint = $(id)\n")).await);
        assert!(!helper_check(&gateway.replace("ListenPort = 51820", "ListenPort = 1;id")).await);
        assert!(!helper_check("[Peer]\nPublicKey = abc=\n").await);
    }
}
