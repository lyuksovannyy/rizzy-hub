use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::{OpsError, Result};

const TIMEOUT: Duration = Duration::from_secs(60);

/// One remote server reached with the system `ssh` client, a key the hub owns, and a
/// known_hosts file the hub owns. The host key is pinned on first connect and a changed key
/// is refused...
#[derive(Debug, Clone)]
pub struct SshTarget {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub key_path: PathBuf,
    pub known_hosts: PathBuf,
}

impl SshTarget {
    pub fn validate(&self) -> Result<()> {
        let host_ok = !self.host.is_empty()
            && !self.host.starts_with('-')
            && self
                .host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':'));
        if !host_ok {
            return Err(OpsError::Invalid {
                what: "host",
                value: self.host.clone(),
            });
        }

        let mut user = self.user.chars();
        let user_ok = matches!(user.next(), Some(c) if c.is_ascii_lowercase() || c == '_')
            && user.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-'));
        if !user_ok {
            return Err(OpsError::Invalid {
                what: "user",
                value: self.user.clone(),
            });
        }

        Ok(())
    }

    /// Runs a remote command. The remote side always goes through a shell, so every argument
    /// is single-quoted...
    pub fn command(&self, remote_args: &[&str]) -> Result<Command> {
        self.validate()?;

        let mut command = self.base();
        command.arg("--").arg(remote_command(remote_args));

        Ok(command)
    }

    /// Pipes a script from this repository into `sh -s` on the server. A script that prints
    /// its report and then exits non-zero still counts as a report...
    pub async fn run_script(&self, script: &str) -> Result<String> {
        let output = self.pipe(&["sh", "-s"], script).await?;

        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        if !output.status.success() && stdout.trim().is_empty() {
            return Err(failed(&output));
        }

        Ok(stdout)
    }

    /// Runs a script with positional arguments and fails on a non-zero exit. Each argument is
    /// quoted, so the script sees exactly the values given.
    pub async fn run_script_with(&self, script: &str, args: &[&str], timeout: Duration) -> Result<String> {
        let remote: Vec<&str> = ["sh", "-s", "--"].into_iter().chain(args.iter().copied()).collect();
        let output = self.pipe_for(&remote, script, timeout).await?;
        if !output.status.success() {
            return Err(failed(&output));
        }

        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    /// Runs a remote command with `input` on its stdin and fails on a non-zero exit.
    pub async fn run_with_input(&self, remote_args: &[&str], input: &str) -> Result<String> {
        let output = self.pipe(remote_args, input).await?;
        if !output.status.success() {
            return Err(failed(&output));
        }

        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    /// An interactive login on a terminal the caller owns: `-tt` asks the server for a pty
    /// sized like ours, and the remote side is a fixed script, never input.
    pub(crate) fn interactive(&self, remote_script: &str) -> Result<Command> {
        self.on_pty(&[], format!("{RUNTIME_DIR} {remote_script}"))
    }

    /// One command on a terminal the caller owns. The server ends it when the connection
    /// drops, which it doesn't do for a command without a terminal. `ssh` keeps quiet about
    /// the connection closing, so the output is the command's own.
    pub(crate) fn interactive_command(&self, remote_args: &[&str]) -> Result<Command> {
        self.on_pty(&["-o", "LogLevel=ERROR"], remote_command(remote_args))
    }

    fn on_pty(&self, options: &[&str], remote: String) -> Result<Command> {
        self.validate()?;

        let mut command = self.base_with(&[&["-tt", "-o", "ServerAliveInterval=30"], options].concat());
        command.env("TERM", "xterm-256color").arg("--").arg(remote);

        Ok(command)
    }

    async fn pipe(&self, remote_args: &[&str], input: &str) -> Result<std::process::Output> {
        self.pipe_for(remote_args, input, TIMEOUT).await
    }

    async fn pipe_for(&self, remote_args: &[&str], input: &str, timeout: Duration) -> Result<std::process::Output> {
        let mut command = self.command(remote_args)?;
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = command.spawn().map_err(spawn_error)?;
        let mut stdin = child.stdin.take().expect("stdin is piped");
        stdin.write_all(input.as_bytes()).await?;
        drop(stdin);

        let output = tokio::time::timeout(timeout, child.wait_with_output())
            .await
            .map_err(|_| OpsError::TimedOut { program: "ssh".into() })??;

        Ok(output)
    }

    fn base(&self) -> Command {
        self.base_with(&[])
    }

    fn base_with(&self, options: &[&str]) -> Command {
        let mut command = Command::new("ssh");
        command
            .arg("-i")
            .arg(&self.key_path)
            .arg("-p")
            .arg(self.port.to_string())
            .args(["-o", "BatchMode=yes"])
            .args(["-o", "IdentitiesOnly=yes"])
            .args(["-o", "StrictHostKeyChecking=accept-new"])
            .args(["-o", "ConnectTimeout=10"])
            .arg("-o")
            .arg(format!("UserKnownHostsFile={}", self.known_hosts.display()))
            .args(options)
            .arg(format!("{}@{}", self.user, self.host))
            .kill_on_drop(true);
        command
    }
}

/// Creates an ed25519 key pair for one server and returns the public key line.
pub async fn generate_key(path: &Path) -> Result<String> {
    if let Some(dir) = path.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }

    if !path.exists() {
        let output = Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-C", "rizzy-hub", "-f"])
            .arg(path)
            .output()
            .await
            .map_err(|source| OpsError::Spawn {
                program: "ssh-keygen".into(),
                source,
            })?;

        if !output.status.success() {
            return Err(OpsError::Failed {
                program: "ssh-keygen".into(),
                stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
            });
        }
    }

    let public = tokio::fs::read_to_string(path.with_extension("pub")).await?;

    Ok(public.trim().to_owned())
}

/// With `UsePAM no` in sshd, a session gets no `XDG_RUNTIME_DIR`, so `systemctl --user` can't
/// find the user's manager and rootless Podman keeps its state somewhere else than the services
/// lingering starts. The fallback is where logind puts it.
const RUNTIME_DIR: &str = r#"[ -n "${XDG_RUNTIME_DIR:-}" ] || export XDG_RUNTIME_DIR="/run/user/$(id -u)";"#;

fn remote_command(remote_args: &[&str]) -> String {
    let args: Vec<String> = remote_args.iter().map(|arg| quote(arg)).collect();

    format!("{RUNTIME_DIR} {}", args.join(" "))
}

fn quote(arg: &str) -> String {
    format!("'{}'", arg.replace('\'', r"'\''"))
}

/// Drops a host's pinned key, for when a server is repointed at a new machine.
pub async fn forget_host(known_hosts: &Path, host: &str, port: u16) -> Result<()> {
    if !known_hosts.exists() {
        return Ok(());
    }

    let entry = if port == 22 {
        host.to_owned()
    } else {
        format!("[{host}]:{port}")
    };
    let output = Command::new("ssh-keygen")
        .arg("-R")
        .arg(&entry)
        .arg("-f")
        .arg(known_hosts)
        .output()
        .await
        .map_err(|source| OpsError::Spawn {
            program: "ssh-keygen".into(),
            source,
        })?;

    if !output.status.success() {
        return Err(OpsError::Failed {
            program: "ssh-keygen".into(),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        });
    }

    Ok(())
}

fn failed(output: &std::process::Output) -> OpsError {
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    let stderr = if stderr.is_empty() {
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    } else {
        stderr
    };

    OpsError::Failed {
        program: "ssh".into(),
        stderr,
    }
}

fn spawn_error(source: std::io::Error) -> OpsError {
    OpsError::Spawn {
        program: "ssh".into(),
        source,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(host: &str, user: &str) -> SshTarget {
        SshTarget {
            host: host.into(),
            port: 22,
            user: user.into(),
            key_path: "/tmp/key".into(),
            known_hosts: "/tmp/known_hosts".into(),
        }
    }

    #[test]
    fn remote_commands_get_a_runtime_dir_even_without_pam() {
        assert_eq!(
            remote_command(&["podman", "ps"]),
            format!("{RUNTIME_DIR} 'podman' 'ps'")
        );
    }

    #[test]
    fn interactive_sessions_ask_for_a_pty_before_the_destination() {
        let command = target("server.lan", "podman").interactive("exec tmux").unwrap();
        let args: Vec<_> = command
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let tt = args.iter().position(|a| a == "-tt").unwrap();
        let destination = args.iter().position(|a| a == "podman@server.lan").unwrap();

        assert!(tt < destination);
        assert_eq!(args[destination + 1], "--");
        assert!(args.last().unwrap().ends_with("exec tmux"));
    }

    #[test]
    fn quoting_survives_single_quotes() {
        assert_eq!(quote("it's"), r"'it'\''s'");
    }

    #[test]
    fn hosts_and_users_that_could_become_flags_are_refused() {
        assert!(target("server.lan", "podman").validate().is_ok());
        assert!(target("100.64.1.2", "deploy-1").validate().is_ok());
        assert!(target("-oProxyCommand=x", "podman").validate().is_err());
        assert!(target("server.lan", "-x").validate().is_err());
        assert!(target("server lan", "podman").validate().is_err());
    }
}
