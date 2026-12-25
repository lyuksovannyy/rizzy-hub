//! What `install.sh` decides about trusting the proxy in front of the hub, with stand-ins for
//! `systemctl` and `podman`.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

const OWN_SUBNET: &str = "HUB_TRUSTED_PROXIES=10.89.0.0/24";

/// A home directory with an installed hub.
struct Home(PathBuf);

impl Home {
    fn new(name: &str, settings: &str) -> Self {
        let home = std::env::temp_dir().join(format!("rizzy-installer-{}-{name}", std::process::id()));
        std::fs::create_dir_all(home.join(".config/rizzy-hub")).unwrap();
        std::fs::create_dir_all(home.join("bin")).unwrap();
        let home = Self(home);
        std::fs::write(home.settings_file(), settings).unwrap();
        home.program("podman", "echo 10.89.0.0/24");
        home
    }

    fn settings_file(&self) -> PathBuf {
        self.0.join(".config/rizzy-hub/hub.env")
    }

    fn program(&self, name: &str, script: &str) {
        let path = self.0.join("bin").join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// Runs the installer's check with the hub's port published on `address`, and answers with
    /// the settings it leaves.
    fn check(&self, address: &str) -> String {
        self.program(
            "systemctl",
            &format!("case \"$*\" in *' cat '*) echo 'ExecStart=/usr/bin/podman run --publish {address}:8000:8000 hub' ;; esac"),
        );
        let installer = include_str!("../install.sh").replace("\nmain \"$@\"", "\ntrust_own_proxy");
        let path = format!("{}:{}", self.0.join("bin").display(), std::env::var("PATH").unwrap());

        let run = Command::new("sh")
            .args(["-c", &installer])
            .env("HOME", &self.0)
            .env("PATH", path)
            .output()
            .unwrap();

        assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
        std::fs::read_to_string(self.settings_file()).unwrap()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_installer_stops_trusting_the_proxy_once_the_port_is_open() {
    let home = Home::new("opened", "APP_KEY=base64:kept\n");

    let settings = home.check("127.0.0.1");
    assert!(settings.contains(OWN_SUBNET), "{settings}");
    assert_eq!(home.check("127.0.0.1"), settings, "a second run changes nothing");

    assert_eq!(home.check("192.168.1.10"), "APP_KEY=base64:kept\n");
    let mode = std::fs::metadata(home.settings_file()).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600, "it holds the hub's keys");
}

#[test]
fn the_installer_checks_what_its_first_version_wrote() {
    let home = Home::new(
        "older",
        "APP_KEY=base64:kept\n# The proxy on this machine reaches the hub through this Podman network.\nHUB_TRUSTED_PROXIES=10.89.0.0/24\nLOG_LEVEL=info\n",
    );

    assert_eq!(home.check("0.0.0.0"), "APP_KEY=base64:kept\nLOG_LEVEL=info\n");
}

#[test]
fn the_installer_keeps_the_owners_own_proxy() {
    let settings = "HUB_TRUSTED_PROXIES=192.168.1.5\n";
    let home = Home::new("owner", settings);

    assert_eq!(home.check("0.0.0.0"), settings);
    assert_eq!(home.check("127.0.0.1"), settings);
}
