//! Remote server auto setup: a read-only preflight, then a fixed, idempotent setup script.
//! Both scripts live in this crate and are piped to the server unchanged.

use serde::{Deserialize, Serialize};

use crate::{Result, SshTarget};

pub const PREFLIGHT_SCRIPT: &str = include_str!("../scripts/preflight.sh");
pub const SETUP_SCRIPT: &str = include_str!("../scripts/setup.sh");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckStatus {
    Ok,
    Warn,
    Fail,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Check {
    pub key: String,
    pub status: CheckStatus,
    pub detail: String,
    /// What the person can do about a failed check that setup won't fix...
    pub hint: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Preflight {
    pub hostname: Option<String>,
    pub user: Option<String>,
    pub uid: Option<u32>,
    pub os_id: Option<String>,
    pub checks: Vec<Check>,
}

impl Preflight {
    pub fn is_ready(&self) -> bool {
        !self.checks.is_empty() && self.checks.iter().all(|c| c.status != CheckStatus::Fail)
    }

    /// Whether running the setup script would change something.
    pub fn needs_setup(&self) -> bool {
        self.checks.iter().any(|c| {
            c.status != CheckStatus::Ok && matches!(c.key.as_str(), "linger" | "socket" | "restart" | "quadlet")
        })
    }

    pub fn parse(output: &str) -> Self {
        let mut preflight = Preflight::default();

        for line in output.lines() {
            let fields: Vec<&str> = line.splitn(4, '\t').collect();
            match fields.as_slice() {
                ["info", "hostname", value] => preflight.hostname = Some(value.to_string()),
                ["info", "user", value] => preflight.user = Some(value.to_string()),
                ["info", "uid", value] => preflight.uid = value.parse().ok(),
                ["info", "os_id", value] => preflight.os_id = Some(value.to_string()),
                ["check", key, status, detail] => {
                    let status = match *status {
                        "ok" => CheckStatus::Ok,
                        "warn" => CheckStatus::Warn,
                        _ => CheckStatus::Fail,
                    };
                    preflight.checks.push(Check {
                        key: key.to_string(),
                        status,
                        detail: detail.to_string(),
                        hint: None,
                    });
                }
                _ => {}
            }
        }

        let os_id = preflight.os_id.clone();
        let user = preflight.user.clone().unwrap_or_else(|| "$USER".into());
        for check in &mut preflight.checks {
            if check.status != CheckStatus::Ok {
                check.hint = hint(&check.key, os_id.as_deref(), &user);
            }
        }

        preflight
    }
}

pub async fn preflight(ssh: &SshTarget) -> Result<Preflight> {
    let output = ssh.run_script(PREFLIGHT_SCRIPT).await?;

    Ok(Preflight::parse(&output))
}

pub async fn setup(ssh: &SshTarget) -> Result<String> {
    ssh.run_script(SETUP_SCRIPT).await
}

fn hint(key: &str, os_id: Option<&str>, user: &str) -> Option<String> {
    let install = match os_id {
        Some("debian" | "ubuntu" | "raspbian") => "sudo apt-get install -y podman",
        Some("fedora" | "rhel" | "centos" | "rocky" | "almalinux") => "sudo dnf install -y podman",
        Some("arch" | "manjaro") => "sudo pacman -S podman",
        Some("alpine") => "sudo apk add podman",
        Some("opensuse-leap" | "opensuse-tumbleweed" | "sles") => "sudo zypper install podman",
        _ => "install Podman with your distribution's package manager",
    };

    let hint = match key {
        "podman" => format!("Run once on the server: {install}"),
        "subids" => format!(
            "Run once on the server: sudo usermod --add-subuids 100000-165535 --add-subgids 100000-165535 {user}"
        ),
        "user" => "Create a non-root user for containers and connect as that user.".into(),
        "linger" => "Click Set up, or run once: sudo loginctl enable-linger ".to_owned() + user,
        "socket" | "restart" | "quadlet" => "Click Set up.".into(),
        "wireguard" => "Click Connect WireGuard.".into(),
        "tmux" => format!("Run once on the server: {}", tmux_install(os_id)),
        _ => return None,
    };

    Some(hint)
}

fn tmux_install(os_id: Option<&str>) -> &'static str {
    match os_id {
        Some("debian" | "ubuntu" | "raspbian") => "sudo apt-get install -y tmux",
        Some("fedora" | "rhel" | "centos" | "rocky" | "almalinux") => "sudo dnf install -y tmux",
        Some("arch" | "manjaro") => "sudo pacman -S tmux",
        Some("alpine") => "sudo apk add tmux",
        Some("opensuse-leap" | "opensuse-tumbleweed" | "sles") => "sudo zypper install tmux",
        _ => "install tmux with your distribution's package manager",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUTPUT: &str = "info\tuser\tpodman\ninfo\tuid\t1001\ninfo\thostname\tvps\ninfo\tos_id\tdebian\n\
check\tos\tok\tDebian GNU/Linux 13\ncheck\tpodman\tfail\tPodman is not installed\n\
check\tlinger\twarn\tlinger is off\ncheck\tquadlet\tok\t/home/podman/.config/containers/systemd\n";

    #[test]
    fn parses_checks_and_adds_hints() {
        let preflight = Preflight::parse(OUTPUT);

        assert_eq!(preflight.uid, Some(1001));
        assert_eq!(preflight.hostname.as_deref(), Some("vps"));
        assert_eq!(preflight.checks.len(), 4);
        assert!(!preflight.is_ready());
        assert!(preflight.needs_setup());
        assert_eq!(
            preflight.checks[1].hint.as_deref(),
            Some("Run once on the server: sudo apt-get install -y podman")
        );
        assert!(preflight.checks[0].hint.is_none());
    }

    #[test]
    fn a_missing_tmux_warns_without_blocking_and_says_how_to_install_it() {
        let preflight = Preflight::parse("info\tos_id\tubuntu\ncheck\ttmux\twarn\ttmux is not installed\n");
        let tmux = &preflight.checks[0];

        assert!(preflight.is_ready());
        assert!(!preflight.needs_setup());
        assert_eq!(
            tmux.hint.as_deref(),
            Some("Run once on the server: sudo apt-get install -y tmux")
        );
    }

    #[test]
    fn empty_output_is_not_ready() {
        assert!(!Preflight::parse("").is_ready());
    }
}
