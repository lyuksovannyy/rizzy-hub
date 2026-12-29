//! Remote server auto setup: a read-only preflight, then a fixed, idempotent setup script.
//! Both scripts live in this crate and are piped to the server unchanged.

use std::net::{IpAddr, SocketAddr};

use serde::{Deserialize, Serialize};

use crate::{Result, Runtime, SshTarget};

pub const PREFLIGHT_SCRIPT: &str = include_str!("../scripts/preflight.sh");
pub const SETUP_SCRIPT: &str = include_str!("../scripts/setup.sh");

/// The end of the hint of the check `names`. It says nothing to somebody who installs a new app,
/// which gets a network of its own.
pub const OLD_NETWORKS_STAY: &str =
    " A network that is there already stays without it until it is removed and a deploy makes it again.";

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
    /// The machine's own address on its network, for showing the hub's machine by something
    /// better than the name its container reaches it by.
    #[serde(default)]
    pub address: Option<String>,
    /// The lowest port the server's engine may open, as far as the kernel says; 0 where it runs as root.
    /// `None` where the check couldn't tell.
    #[serde(default)]
    pub port_start: Option<u16>,
    /// Where the hub itself listens, as `127.0.0.1:8000` or `[::1]:8000`. Empty on every machine but its own.
    #[serde(default)]
    pub hub_listens: Vec<String>,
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

    /// Reads the script's report, keeping the checks that matter for the server's runtime.
    pub fn parse(output: &str, runtime: Runtime) -> Self {
        let mut preflight = Preflight::default();
        let mut docker_mode = None;

        for line in output.lines() {
            let fields: Vec<&str> = line.splitn(4, '\t').collect();
            match fields.as_slice() {
                ["info", "hostname", value] => preflight.hostname = Some(value.to_string()),
                ["info", "user", value] => preflight.user = Some(value.to_string()),
                ["info", "uid", value] => preflight.uid = value.parse().ok(),
                ["info", "os_id", value] => preflight.os_id = Some(value.to_string()),
                ["info", "address", value] => {
                    preflight.address = value.parse::<std::net::Ipv4Addr>().ok().map(|a| a.to_string())
                }
                ["info", "port_start", value] => preflight.port_start = value.parse().ok(),
                ["info", "docker_mode", value] => docker_mode = Some(*value),
                ["info", "hub_listens", value] => preflight.hub_listens.extend(listener(value)),
                ["check", key, _, _] if !concerns(key, runtime) => {}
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

        preflight.port_start = match (runtime, docker_mode) {
            (Runtime::Podman, _) if preflight.uid == Some(0) => Some(0),
            (Runtime::Docker, Some("root")) => Some(0),
            // Without an answer from its daemon it may well run as root.
            (Runtime::Docker, None) => None,
            _ => preflight.port_start,
        };

        let os_id = preflight.os_id.clone();
        let user = preflight.user.clone().unwrap_or_else(|| "$USER".into());
        for check in &mut preflight.checks {
            if check.status != CheckStatus::Ok {
                check.hint = hint(&check.key, os_id.as_deref(), &user, &check.detail);
            }
        }

        preflight
    }
}

/// An address with its port as Rust reads it. Podman writes `::1:8000`, without the brackets.
fn listener(at: &str) -> Option<String> {
    let (address, port) = at.trim().rsplit_once(':')?;
    let address: IpAddr = address.trim_matches(['[', ']']).parse().ok()?;

    Some(SocketAddr::new(address, port.parse().ok()?).to_string())
}

pub async fn preflight(ssh: &SshTarget, runtime: Runtime) -> Result<Preflight> {
    let output = ssh.run_script(PREFLIGHT_SCRIPT).await?;

    Ok(Preflight::parse(&output, runtime))
}

/// The script reports on both runtimes; a server answers only for the one it is set to.
fn concerns(key: &str, runtime: Runtime) -> bool {
    match key {
        "podman" | "names" | "subids" | "linger" | "socket" | "restart" | "quadlet" | "health" => {
            runtime == Runtime::Podman
        }
        "docker" | "access" | "boot" => runtime == Runtime::Docker,
        _ => true,
    }
}

pub async fn setup(ssh: &SshTarget) -> Result<String> {
    ssh.run_script(SETUP_SCRIPT).await
}

fn hint(key: &str, os_id: Option<&str>, user: &str, detail: &str) -> Option<String> {
    let install = match os_id {
        Some("debian" | "ubuntu" | "raspbian") => "sudo apt-get install -y podman",
        Some("fedora" | "rhel" | "centos" | "rocky" | "almalinux") => "sudo dnf install -y podman",
        Some("arch" | "manjaro") => "sudo pacman -S podman",
        Some("alpine") => "sudo apk add podman",
        Some("opensuse-leap" | "opensuse-tumbleweed" | "sles") => "sudo zypper install podman",
        _ => "install Podman with your distribution's package manager",
    };

    let hint = match key {
        "podman" if detail.contains("can't change") => {
            "Deploys work. To close that gap, update the server to a system release with Podman 5.1 or newer.".into()
        }
        "podman" => format!("Run once on the server: {install}"),
        "names" => format!(
            "{}.{OLD_NETWORKS_STAY}",
            names_install(os_id, detail.contains("dnsname"))
        ),
        "subids" => format!(
            "Run once on the server: sudo usermod --add-subuids 100000-165535 --add-subgids 100000-165535 {user}"
        ),
        "docker" if detail.contains("too old") => {
            "Upgrade Docker to version 25 or newer: https://docs.docker.com/engine/install/".into()
        }
        "docker" => format!("Run once on the server: {}", docker_install(os_id)),
        "access" => format!(
            "Run once on the server: sudo usermod -aG docker {user}. This lets {user} control the whole machine, \
             as Docker's daemon runs as root."
        ),
        "boot" => "Run once on the server: sudo systemctl enable docker".into(),
        "user" => "Create a non-root user for containers and connect as that user.".into(),
        "linger" => "Click Set up, or run once: sudo loginctl enable-linger ".to_owned() + user,
        "socket" | "restart" | "quadlet" => "Click Set up.".into(),
        "health" => format!(
            "Run once on the server: sudo loginctl enable-linger {user}{}, then log in again.",
            match os_id {
                Some("debian" | "ubuntu" | "raspbian") => ", and sudo apt-get install -y dbus-user-session",
                _ => ", and install your distribution's dbus-user-session (the user D-Bus)",
            }
        ),
        "wireguard" => "Click Connect WireGuard.".into(),
        "tmux" => format!("Run once on the server: {}", tmux_install(os_id)),
        _ => return None,
    };

    Some(hint)
}

/// What gives Podman's networks a DNS: a plugin for the old network backend, a program of its own for
/// the newer one. Changing the backend instead would delete every container and volume.
fn names_install(os_id: Option<&str>, is_cni: bool) -> &'static str {
    match (os_id, is_cni) {
        (Some("debian" | "ubuntu" | "raspbian"), true) => {
            "Run once on the server: sudo apt-get install -y golang-github-containernetworking-plugin-dnsname"
        }
        (_, true) => "Install the CNI plugin dnsname on the server",
        (Some("debian" | "ubuntu" | "raspbian"), false) => {
            "Run once on the server: sudo apt-get install -y aardvark-dns"
        }
        (Some("fedora" | "rhel" | "centos" | "rocky" | "almalinux"), false) => {
            "Run once on the server: sudo dnf install -y aardvark-dns"
        }
        (Some("arch" | "manjaro"), false) => "Run once on the server: sudo pacman -S aardvark-dns",
        _ => "Install aardvark-dns on the server",
    }
}

fn docker_install(os_id: Option<&str>) -> &'static str {
    match os_id {
        Some("debian" | "ubuntu" | "raspbian") => "sudo apt-get install -y docker.io",
        Some("fedora") => "sudo dnf install -y moby-engine",
        Some("arch" | "manjaro") => "sudo pacman -S docker",
        Some("alpine") => "sudo apk add docker",
        Some("opensuse-leap" | "opensuse-tumbleweed" | "sles") => "sudo zypper install docker",
        _ => "install Docker: https://docs.docker.com/engine/install/",
    }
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
        let preflight = Preflight::parse(OUTPUT, Runtime::Podman);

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
        let preflight = Preflight::parse(
            "info\tos_id\tubuntu\ncheck\ttmux\twarn\ttmux is not installed\n",
            Runtime::Podman,
        );
        let tmux = &preflight.checks[0];

        assert!(preflight.is_ready());
        assert!(!preflight.needs_setup());
        assert_eq!(
            tmux.hint.as_deref(),
            Some("Run once on the server: sudo apt-get install -y tmux")
        );
    }

    /// What the script says with stand-ins for the programs that would tell of this machine.
    /// `podman` and `docker` are the scripts of theirs.
    fn report(podman: &str, docker: &str) -> String {
        use std::os::unix::fs::PermissionsExt;
        use std::sync::atomic::{AtomicUsize, Ordering};

        static RUNS: AtomicUsize = AtomicUsize::new(0);
        let bin = std::env::temp_dir().join(format!(
            "rizzy-preflight-{}-{}",
            std::process::id(),
            RUNS.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&bin).unwrap();
        for program in ["podman", "docker", "systemctl", "loginctl", "sudo"] {
            let answer = match program {
                "podman" => podman,
                "docker" => docker,
                _ => "exit 1",
            };
            let path = bin.join(program);
            std::fs::write(&path, format!("#!/bin/sh\n{answer}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let output = std::process::Command::new("sh")
            .args(["-c", PREFLIGHT_SCRIPT])
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .output()
            .unwrap();
        std::fs::remove_dir_all(&bin).unwrap();

        // Debian, whatever this machine is.
        String::from_utf8_lossy(&output.stdout).into_owned() + "info\tos_id\tdebian\n"
    }

    fn podman_checks(version: &str, network: &str) -> Vec<Check> {
        let podman = format!(
            "case $1 in version) echo {version} ;; info) {network} ;; port) exit 125 ;; *) echo podman version {version} ;; esac"
        );

        Preflight::parse(&report(&podman, "exit 1"), Runtime::Podman).checks
    }

    fn podman_check(version: &str) -> Check {
        let checks = podman_checks(version, "exit 125");
        checks.into_iter().find(|check| check.key == "podman").unwrap()
    }

    #[test]
    fn a_podman_whose_networks_have_no_dns_is_warned_about() {
        let names = |network: &str| {
            let checks = podman_checks("4.9.3", network);
            checks.into_iter().find(|check| check.key == "names")
        };

        for (network, missing, package) in [
            (
                "echo 'cni '",
                "dnsname",
                "golang-github-containernetworking-plugin-dnsname",
            ),
            ("echo 'netavark '", "aardvark-dns", "install -y aardvark-dns"),
        ] {
            let check = names(network).unwrap();
            assert_eq!(check.status, CheckStatus::Warn);
            assert!(check.detail.contains(missing), "{}", check.detail);
            assert!(check.hint.unwrap().contains(package));
        }
        for network in [
            "echo 'cni /usr/lib/cni/dnsname'",
            "echo 'netavark /usr/lib/podman/aardvark-dns'",
        ] {
            assert_eq!(names(network).unwrap().status, CheckStatus::Ok, "{network}");
        }
        assert!(names("exit 125").is_none(), "one that can't tell");
    }

    #[test]
    fn a_podman_that_cannot_change_policies_is_warned_about() {
        for version in ["4.9.3", "5.0.3"] {
            let check = podman_check(version);
            assert_eq!(check.status, CheckStatus::Warn, "{version}");
            assert!(check.detail.contains("can't change how a container restarts; 5.1 can."));
            assert!(check.hint.unwrap().contains("Podman 5.1 or newer"));
        }
        for version in ["5.1.0", "5.4.2", "6.2.1"] {
            assert_eq!(podman_check(version).status, CheckStatus::Ok, "{version}");
        }
    }

    #[test]
    fn the_check_tells_the_lowest_port_an_engine_may_open() {
        let docker = |options: &str| {
            let answers = format!("case $1 in version) echo 29.10.2 ;; info) {options} ;; esac");
            report("exit 1", &answers)
        };
        let start = |output: &str, runtime| Preflight::parse(output, runtime).port_start;
        // What the kernel of the machine that runs this says, in place of a number of its own.
        let kernel: u16 = std::fs::read_to_string("/proc/sys/net/ipv4/ip_unprivileged_port_start")
            .unwrap()
            .trim()
            .parse()
            .unwrap();

        let rootless = docker("echo '[name=seccomp,profile=builtin name=rootless name=cgroupns]'");
        assert_eq!(start(&rootless, Runtime::Docker), Some(kernel));
        let as_root = docker("echo '[name=seccomp,profile=builtin name=cgroupns]'");
        assert_eq!(start(&as_root, Runtime::Docker), Some(0));
        let silent = docker("echo '[]'; exit 1");
        assert_eq!(start(&silent, Runtime::Docker), None);
        assert_eq!(start(&report("exit 1", "exit 1"), Runtime::Docker), None);

        for (number, read) in [("1024", Some(1024)), ("80", Some(80)), ("", None)] {
            let output = format!("info\tuid\t1001\ninfo\tport_start\t{number}\ninfo\tdocker_mode\troot\n");
            assert_eq!(start(&output, Runtime::Podman), read, "{number}");
        }
        assert_eq!(
            start("info\tuid\t0\ninfo\tport_start\t1024\n", Runtime::Podman),
            Some(0)
        );
    }

    #[test]
    fn the_check_tells_where_the_hub_listens() {
        let listens = |port: &str| {
            let podman = format!("case \"$1 $2\" in 'port rizzy-hub') {port} ;; *) exit 125 ;; esac");
            Preflight::parse(&report(&podman, "exit 1"), Runtime::Podman).hub_listens
        };

        assert_eq!(
            listens("printf '8000/tcp -> %s\\n' 127.0.0.1:8000 ::1:8000 '[::]:8001' 0.0.0.0:8002"),
            ["127.0.0.1:8000", "[::1]:8000", "[::]:8001", "0.0.0.0:8002"]
        );
        assert!(listens("echo 'Error: no container with name rizzy-hub' >&2; exit 125").is_empty());
    }

    #[test]
    fn a_check_from_before_reads_without_the_new_facts() {
        let stored = r#"{"hostname":"vps","user":"podman","uid":1001,"os_id":"debian","checks":[]}"#;
        let preflight: Preflight = serde_json::from_str(stored).unwrap();

        assert_eq!(preflight.hostname.as_deref(), Some("vps"));
        assert_eq!(preflight.port_start, None);
        assert!(preflight.hub_listens.is_empty());
    }

    #[test]
    fn a_docker_server_answers_only_for_docker() {
        let output = format!(
            "{OUTPUT}check\tdocker\tok\tDocker 26.1.5\ncheck\taccess\tfail\tpodman can't reach the Docker daemon\n"
        );
        let preflight = Preflight::parse(&output, Runtime::Docker);
        let keys: Vec<&str> = preflight.checks.iter().map(|c| c.key.as_str()).collect();

        assert_eq!(keys, ["os", "docker", "access"]);
        assert!(!preflight.needs_setup());
        assert!(
            preflight.checks[2]
                .hint
                .as_deref()
                .unwrap()
                .contains("sudo usermod -aG docker podman")
        );
        assert_eq!(Preflight::parse(&output, Runtime::Podman).checks.len(), 4);
    }

    #[test]
    fn a_missing_user_session_warns_podman_servers_only() {
        let output = format!("{OUTPUT}check\thealth\twarn\tno systemd session for podman\n");
        let podman = Preflight::parse(&output, Runtime::Podman);
        let check = podman.checks.iter().find(|c| c.key == "health").unwrap();

        assert_eq!(check.status, CheckStatus::Warn);
        assert_eq!(
            check.hint.as_deref(),
            Some(
                "Run once on the server: sudo loginctl enable-linger podman, and sudo apt-get install -y \
                 dbus-user-session, then log in again."
            )
        );
        assert!(
            !Preflight::parse(&output, Runtime::Docker)
                .checks
                .iter()
                .any(|c| c.key == "health")
        );
    }

    #[test]
    fn empty_output_is_not_ready() {
        assert!(!Preflight::parse("", Runtime::Podman).is_ready());
    }
}
