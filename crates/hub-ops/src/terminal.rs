//! An interactive shell on a server, attached to a tmux session so it outlives the browser tab.

use pty_process::{Pty, Size};
use tokio::process::Child;

use crate::{OpsError, Result, SshTarget};

/// The one tmux session the hub attaches to on every server. Two tabs share it.
pub const SESSION: &str = "rizzy";

/// Runs on the server. `new-session -A` attaches when the session exists, so a closed tab
/// leaves the shell running and the next one picks it up...
const ATTACH: &str = r#"if command -v tmux >/dev/null 2>&1; then exec tmux new-session -A -s rizzy; fi; echo "tmux is not installed: this shell ends when you close the tab."; exec "${SHELL:-/bin/sh}" -l"#;

pub struct Terminal {
    pub pty: Pty,
    pub child: Child,
}

/// Opens the pty locally and runs `ssh -tt` on it, so a resize here reaches the server as a
/// window change.
pub fn open(ssh: &SshTarget, rows: u16, cols: u16) -> Result<Terminal> {
    let (pty, pts) = pty_process::open().map_err(pty_error)?;
    pty.resize(Size::new(rows, cols)).map_err(pty_error)?;

    let command = pty_process::Command::from(ssh.interactive(ATTACH)?);
    let child = command.spawn(pts).map_err(|error| OpsError::Spawn {
        program: "ssh".into(),
        source: std::io::Error::other(error.to_string()),
    })?;

    Ok(Terminal { pty, child })
}

pub fn resize(pty: &pty_process::OwnedWritePty, rows: u16, cols: u16) -> Result<()> {
    pty.resize(Size::new(rows.max(1), cols.max(1))).map_err(pty_error)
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
}
