//! Commands on a terminal: the shell on a server, which lives in a tmux session and outlives the
//! browser tab, the shells in a container and on a volume, which don't, and a container's log while
//! it grows.

use std::time::Duration;

pub use pty_process::Pty;
use pty_process::Size;
use tokio::io::AsyncReadExt;
use tokio::process::{Child, Command};

use crate::containers::{Action, check_name};
use crate::volume_files::helper_options;
use crate::{Containers, OpsError, Result, SshTarget, hex};

/// The one tmux session the hub attaches to on every server. Two tabs share it.
pub const SESSION: &str = "rizzy";

/// Runs on the server. `new-session -A` attaches when the session exists, so a closed tab
/// leaves the shell running and the next one picks it up...
const ATTACH: &str = r#"if command -v tmux >/dev/null 2>&1; then exec tmux new-session -A -s rizzy; fi; echo "tmux is not installed: this shell ends when you close the tab."; exec "${SHELL:-/bin/sh}" -l"#;

/// Runs in the container.
const SHELL: &str = "if command -v bash >/dev/null 2>&1; then exec bash; fi; exec sh";

/// Frees Ctrl-P, which the engines otherwise hold back as the start of "detach". Neither can be told
/// everywhere to have no such keys (Docker never, Podman 5.4 not in a `run` through its remote
/// client), so they get two nobody types in a shell.
const DETACH_KEYS: &str = "--detach-keys=ctrl-@,ctrl-_";

/// Marks the processes of one shell, so they can be found again.
const MARK: &str = "RIZZY_SHELL";

/// Runs in the container with a shell's mark as `$1`. Docker leaves a shell running, and
/// whatever runs in it, when the terminal it was opened on goes away...
const HANG_UP: &str = r#"for dir in /proc/[0-9]*; do grep -qs "RIZZY_SHELL=$1" "$dir/environ" && kill -HUP "${dir#/proc/}"; done 2>/dev/null; true"#;

/// A log's lines end where they end, whatever the terminal's size says.
const LOG_ROWS: u16 = 50;
const LOG_COLS: u16 = 400;

/// The start of the name of a container a volume's shell runs in. `hubs_part` knows it by
/// `rizzy-hub-`.
const VOLUME_SHELL: &str = "rizzy-hub-volume-";

/// Looks for the container of a closed shell until there is none any more.
const HANG_UP_ATTEMPTS: u32 = 4;
const HANG_UP_PAUSE: Duration = Duration::from_secs(1);

pub struct Terminal {
    pub pty: Pty,
    pub child: Child,
}

/// A shell in a container, to be hung up once its terminal is closed.
pub struct ContainerShell {
    containers: Containers,
    container: String,
    mark: String,
}

/// Opens the pty locally and runs `ssh -tt` on it, so a resize here reaches the server as a
/// window change.
pub fn open(ssh: &SshTarget, rows: u16, cols: u16) -> Result<Terminal> {
    spawn(ssh.interactive(ATTACH)?, Size::new(rows, cols), "ssh")
}

/// A shell in a running container: bash where the image has it, sh otherwise.
pub fn open_container(containers: &Containers, name: &str, rows: u16, cols: u16) -> Result<(Terminal, ContainerShell)> {
    check_name(name)?;
    let shell = ContainerShell {
        containers: containers.clone(),
        container: name.to_owned(),
        mark: hex(16),
    };
    let mark = format!("{MARK}={}", shell.mark);
    let command = containers.interactive(&[
        "exec",
        "--interactive",
        "--tty",
        DETACH_KEYS,
        "--env",
        "TERM=xterm-256color",
        "--env",
        &mark,
        name,
        "sh",
        "-c",
        SHELL,
    ])?;

    Ok((spawn(command, Size::new(rows, cols), containers.program())?, shell))
}

impl ContainerShell {
    /// Ends the shell and what was started in it, except for what was told to outlive it.
    pub async fn hang_up(self) -> Result<()> {
        self.containers
            .exec_in(&self.container, &["sh", "-c", HANG_UP, "sh", &self.mark])
            .await
            .map(drop)
    }
}

/// A shell on a volume, in a helper container that is to be removed once its terminal is closed.
pub struct VolumeShell {
    containers: Containers,
    name: String,
}

/// A shell on a volume, whether or not a container runs on it. `image` is the helper's, or the
/// one of a container that has the volume where the helper's can't be had. The volume has to be
/// there: the engine would make a missing one.
pub fn open_volume(
    containers: &Containers,
    volume: &str,
    image: &str,
    rows: u16,
    cols: u16,
) -> Result<(Terminal, VolumeShell)> {
    check_name(volume)?;
    if image.is_empty() || image.starts_with('-') {
        return Err(OpsError::Invalid {
            what: "image",
            value: image.to_owned(),
        });
    }
    let shell = VolumeShell {
        containers: containers.clone(),
        name: format!("{VOLUME_SHELL}{}", hex(8)),
    };
    let options = [
        "--tty",
        DETACH_KEYS,
        "--env",
        "TERM=xterm-256color",
        // An app's own image may start as somebody who can't read what is in the volume.
        "--user",
        "0",
    ];
    let args = helper_options(volume, true, &shell.name, &options);
    let mut args: Vec<&str> = args.iter().map(String::as_str).collect();
    args.extend([image, "-c", SHELL]);
    let command = containers.interactive(&args)?;

    Ok((spawn(command, Size::new(rows, cols), containers.program())?, shell))
}

impl VolumeShell {
    /// Removes the container, and with it everything that runs in it. An engine that was still
    /// starting it when the terminal closed finishes that first, so this looks more than once.
    pub async fn hang_up(self) -> Result<()> {
        for attempt in 0..HANG_UP_ATTEMPTS {
            if attempt > 0 {
                tokio::time::sleep(HANG_UP_PAUSE).await;
            }
            // Docker refuses to remove what isn't there, or is going already...
            let removed = self.containers.act(&self.name, Action::Remove).await;
            if attempt > 0 && self.containers.inspect(&self.name).await?.is_none() {
                return Ok(());
            }
            if attempt + 1 == HANG_UP_ATTEMPTS {
                return removed;
            }
        }

        Ok(())
    }
}

/// A container's output from `tail` lines back, and everything it prints from then on.
pub struct Log {
    terminal: Terminal,
    /// Bytes of a line whose end hasn't arrived.
    rest: Vec<u8>,
}

/// Follows a container's log. On a terminal, stdout and stderr arrive in the order they were
/// written, and the engine's client ends with it. `since` counts seconds back from now.
pub fn follow_log(containers: &Containers, name: &str, tail: u32, since: Option<u32>) -> Result<Log> {
    check_name(name)?;
    let tail = tail.to_string();
    let since = since.map(|seconds| format!("{seconds}s"));
    let mut args = vec!["logs", "--follow", "--timestamps", "--tail", &tail];
    if let Some(since) = &since {
        args.extend(["--since", since]);
    }
    args.push(name);

    Ok(Log {
        terminal: spawn(
            containers.interactive(&args)?,
            Size::new(LOG_ROWS, LOG_COLS),
            containers.program(),
        )?,
        rest: Vec::new(),
    })
}

impl Log {
    /// Whether the engine's client had nothing to complain about, once `read` is through.
    pub async fn ended_well(&mut self) -> bool {
        self.terminal.child.wait().await.is_ok_and(|status| status.success())
    }

    /// The next whole lines, or `None` once the container has stopped. Can be dropped and
    /// called again without losing anything.
    pub async fn read(&mut self) -> Option<Vec<String>> {
        let mut buffer = vec![0u8; 32 * 1024];
        loop {
            // The kernel answers with an error, not an empty read, once the client is gone...
            let read = self.terminal.pty.read(&mut buffer).await.unwrap_or(0);
            if read == 0 {
                let rest = std::mem::take(&mut self.rest);
                return (!rest.is_empty()).then(|| vec![line(&rest)]);
            }
            self.rest.extend_from_slice(&buffer[..read]);

            if let Some(end) = self.rest.iter().rposition(|byte| *byte == b'\n') {
                let whole: Vec<u8> = self.rest.drain(..=end).collect();
                return Some(whole[..end].split(|byte| *byte == b'\n').map(line).collect());
            }
        }
    }
}

/// The terminal ends its lines with `\r\n`.
fn line(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim_end_matches('\r').to_owned()
}

pub fn resize(pty: &pty_process::OwnedWritePty, rows: u16, cols: u16) -> Result<()> {
    pty.resize(Size::new(rows.max(1), cols.max(1))).map_err(pty_error)
}

fn spawn(command: Command, size: Size, program: &str) -> Result<Terminal> {
    let (pty, pts) = pty_process::open().map_err(pty_error)?;
    pty.resize(size).map_err(pty_error)?;

    let child = pty_process::Command::from(command)
        .spawn(pts)
        .map_err(|error| OpsError::Spawn {
            program: program.into(),
            source: std::io::Error::other(error.to_string()),
        })?;

    Ok(Terminal { pty, child })
}

fn pty_error(error: pty_process::Error) -> OpsError {
    OpsError::Io(std::io::Error::other(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_remote_script_names_the_shared_session() {
        assert!(ATTACH.contains(&format!("new-session -A -s {SESSION}")));
    }

    #[test]
    fn a_shell_never_asks_for_no_detach_keys() {
        // Podman 5.4 refuses that for a `run` through its remote client, as on the hub's own machine.
        assert!(
            DETACH_KEYS
                .strip_prefix("--detach-keys=")
                .is_some_and(|keys| !keys.is_empty())
        );
    }

    #[test]
    fn a_shell_is_found_by_the_mark_it_was_started_with() {
        assert!(HANG_UP.contains(&format!("{MARK}=$1")));
    }

    #[test]
    fn only_container_names_reach_the_engine() {
        for name in ["--privileged", "web; reboot", ""] {
            assert!(open_container(&Containers::local(), name, 24, 80).is_err());
            assert!(open_volume(&Containers::local(), name, "debian", 24, 80).is_err());
            assert!(follow_log(&Containers::local(), name, 10, None).is_err());
        }
        assert!(open_volume(&Containers::local(), "data", "--privileged", 24, 80).is_err());
    }
}
