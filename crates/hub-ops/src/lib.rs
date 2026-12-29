//! Podman, SSH and host operations for Rizzy Hub.
//!
//! This crate never imports the web framework, so a breaking Laravel for Rust beta release
//! can't reach it. Every command is spawned with an argument vector; nothing is built by
//! interpolating strings into a local shell.

pub mod archive;
pub mod bundle;
pub mod compose;
pub mod compose_database;
pub mod compose_edit;
pub mod compose_errors;
pub mod compose_ports;
pub mod containers;
pub mod database;
mod error;
pub mod garage;
pub mod git;
pub mod health;
pub mod host;
pub mod inventory;
pub mod labels;
mod middleware;
pub mod outpost;
pub mod proxy;
pub mod rollout;
mod run_env;
mod runtime;
pub mod setup;
pub mod ssh;
pub mod standstill;
pub mod steady;
pub mod terminal;
pub mod volume_files;
pub mod wireguard;

pub use ssh::{forget_host, generate_key};

pub use compose::{Build, Stack, StackService, Step, StreamedBuild, Volume, VolumeKind};
pub use containers::{Action, Container, Containers, ImageRemoval, RunSpec, Service};
pub use database::{Engine, ManagedDatabase};
pub use error::{OpsError, Result};
pub use health::{Health, HealthTest, Healthcheck, Timing, Until, Wait};
pub use inventory::{ContainerDetails, Image};
pub use labels::Display;
pub use runtime::Runtime;
pub use setup::{Check, CheckStatus, Preflight};
pub use ssh::SshTarget;
pub use standstill::Standstill;
pub use volume_files::FileError;

/// Where a container command runs: on this machine, or on a remote server over SSH.
#[derive(Debug, Clone)]
pub enum Target {
    Local,
    Remote(SshTarget),
}

/// Container names and IDs as Podman accepts them, and nothing else, so they are safe to pass
/// through to a remote shell...
pub fn is_valid_name(name: &str) -> bool {
    let mut chars = name.chars();

    matches!(chars.next(), Some(c) if c.is_ascii_alphanumeric())
        && name.len() <= 128
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// `len` random bytes as lowercase hex: safe in URLs, env files and shell arguments alike.
pub fn hex(len: usize) -> String {
    let mut bytes = vec![0u8; len];
    getrandom::fill(&mut bytes).expect("the OS random source is available");

    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::is_valid_name;

    #[test]
    fn names_are_restricted_to_podman_characters() {
        assert!(is_valid_name("rizzy-t3-1"));
        assert!(is_valid_name("3f2a9c1e5b7d"));
        assert!(!is_valid_name("-rm"));
        assert!(!is_valid_name("a;rm -rf /"));
        assert!(!is_valid_name("a b"));
        assert!(!is_valid_name(""));
    }
}
