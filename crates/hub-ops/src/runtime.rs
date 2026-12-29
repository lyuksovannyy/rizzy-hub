//! The two container engines a server may run. Their command lines agree on most things; the
//! places where they don't are spelled out here, so everything else can build one set of steps.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::compose::Step;
use crate::health::HealthTest;
use crate::inventory::parse_size;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Runtime {
    /// Rootless, for the server's SSH user. The hub's own machine always runs this one.
    #[default]
    Podman,
    /// Whatever `docker` reaches for the server's SSH user: the system daemon or a rootless one.
    Docker,
}

impl Runtime {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "podman" => Some(Self::Podman),
            "docker" => Some(Self::Docker),
            _ => None,
        }
    }

    pub fn program(self) -> &'static str {
        match self {
            Self::Podman => "podman",
            Self::Docker => "docker",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Podman => "Podman",
            Self::Docker => "Docker",
        }
    }

    /// Creates a network unless it is there already. Docker can't be told to skip an existing
    /// one, so there the step is allowed to fail.
    pub(crate) fn create_network(self, name: &str, label: Option<&str>) -> Step {
        let mut args = vec!["network".to_owned(), "create".to_owned()];
        if self == Self::Podman {
            args.push("--ignore".into());
        }
        if let Some(label) = label {
            args.extend(["--label".into(), label.to_owned()]);
        }
        args.push(name.to_owned());

        let step = Step::new(format!("Network {name}"), args);
        match self {
            Self::Podman => step,
            Self::Docker => step.tolerant(),
        }
    }

    /// Creates a volume unless it is there already, which Docker does without being asked.
    pub(crate) fn create_volume(self, name: &str, label: &str) -> Step {
        let mut args = vec!["volume".to_owned(), "create".to_owned()];
        if self == Self::Podman {
            args.push("--ignore".into());
        }
        args.extend(["--label".into(), label.to_owned(), name.to_owned()]);

        Step::new(format!("Volume {name}"), args)
    }

    /// The start of a `run` for a long-lived container. Docker has no `--replace`, so a
    /// container of the same name has to be removed first.
    pub(crate) fn run_detached(self) -> Vec<String> {
        let flags: &[&str] = match self.replaces_by_itself() {
            true => &["run", "--detach", "--replace"],
            false => &["run", "--detach"],
        };

        flags.iter().map(|flag| (*flag).to_owned()).collect()
    }

    /// Whether `run_detached` takes a container of the same name away.
    pub(crate) fn replaces_by_itself(self) -> bool {
        self == Self::Podman
    }

    /// Whether `ps` has all there is to know about a container, as JSON. Docker prints its labels as
    /// one comma-joined string.
    pub(crate) fn lists_in_full(self) -> bool {
        self == Self::Podman
    }

    /// Whether images are built as steps of the deploy, from a copy of the repository on the machine.
    /// A Docker daemon is streamed each context before.
    pub(crate) fn builds_on_its_machine(self) -> bool {
        self == Self::Podman
    }

    /// The flags that let a built image keep the `HEALTHCHECK` of its Dockerfile. Podman's own format
    /// has no place for one.
    pub(crate) fn image_format(self) -> &'static [&'static str] {
        match self {
            Self::Podman => &["--format", "docker"],
            Self::Docker => &[],
        }
    }

    /// Whether health checks are started by the user's systemd session, which can be missing. Such an
    /// engine runs the first one right at the start, whatever the interval.
    pub(crate) fn checks_from_the_session(self) -> bool {
        self == Self::Podman
    }

    /// Whether `volume export` and `volume import` are there.
    pub(crate) fn exports_volumes(self) -> bool {
        self == Self::Podman
    }

    /// Whether `can_change_restart` depends on the version, which takes a question to find out.
    pub(crate) fn may_lack_restart_changes(self) -> bool {
        self == Self::Podman
    }

    /// Whether `update --restart` is there: Podman has it since 5.1. An unreadable version says no.
    pub fn can_change_restart(self, version: &str) -> bool {
        let mut parts = version.trim().split('.').map(|part| {
            let digits = part.find(|c: char| !c.is_ascii_digit()).unwrap_or(part.len());
            part[..digits].parse::<u32>().unwrap_or(0)
        });
        let (major, minor) = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));

        self == Self::Docker || (major, minor) >= (5, 1)
    }

    /// Whether a network may come without a DNS for its containers, as Podman makes it on a machine
    /// that lacks the program for that. Docker has its own.
    pub(crate) fn may_lack_dns(self) -> bool {
        self == Self::Podman
    }

    /// Joins every network under one alias. Docker takes `--network-alias` for a single
    /// network only, so there each network carries its own; several `--network` on one `run`
    /// is why the preflight asks for Docker 25.
    pub(crate) fn networks(self, networks: &[&str], alias: &str) -> Vec<String> {
        match self {
            Self::Podman => networks
                .iter()
                .flat_map(|network| ["--network".to_owned(), (*network).to_owned()])
                .chain(["--network-alias".to_owned(), alias.to_owned()])
                .collect(),
            Self::Docker => networks
                .iter()
                .flat_map(|network| ["--network".to_owned(), format!("name={network},alias={alias}")])
                .collect(),
        }
    }

    /// The `--entrypoint` flag, and what of the entrypoint has to go in front of the command
    /// instead: Docker's flag takes the program alone, Podman's a whole JSON list.
    pub(crate) fn entrypoint(self, entrypoint: &[String]) -> (Vec<String>, Vec<String>) {
        match self {
            Self::Podman => (
                vec![
                    "--entrypoint".into(),
                    serde_json::to_string(entrypoint).unwrap_or_default(),
                ],
                Vec::new(),
            ),
            Self::Docker => (
                vec!["--entrypoint".into(), entrypoint.first().cloned().unwrap_or_default()],
                entrypoint.iter().skip(1).cloned().collect(),
            ),
        }
    }

    /// The `--health-cmd` value for `test`, always as one shell line. Both engines run a plain
    /// string through the container's `/bin/sh -c`, so an exec-form test is quoted into a line
    /// the shell splits back into the same arguments. The JSON form would spare the shell, but
    /// Docker's flag has none and Podman 5.4 stores `["CMD", ...]` as one unrunnable word.
    pub(crate) fn health_cmd(self, test: &HealthTest) -> String {
        let line = match test {
            // A NUL byte is all `try_join` refuses, and `Health::parse` refuses it first.
            HealthTest::Exec(args) => shlex::try_join(args.iter().map(String::as_str)).unwrap_or_default(),
            HealthTest::Shell(line) => line.clone(),
        };
        // Podman reads a value that parses as a JSON list as the exec form; a shell line that
        // happens to be one is kept a shell line.
        let json_list = serde_json::from_str::<Vec<String>>(&line).is_ok();
        match self {
            Self::Podman if json_list => format!("eval {}", shlex::try_quote(&line).unwrap_or_default()),
            _ => line,
        }
    }

    /// Podman 5.4, which Debian 13 ships, has no `--health-start-interval` and refuses to run
    /// with it, so only Docker gets Compose's `start_interval`.
    pub(crate) fn has_health_start_interval(self) -> bool {
        self == Self::Docker
    }

    /// Podman has no daemon, so after a reboot only podman-restart.service starts containers,
    /// and it starts only `always` ones. `unless-stopped` would leave the service down; a Stop
    /// from the hub sets the policy to `no` instead. Docker's daemon honours both.
    pub(crate) fn restart_policy(self, restart: &str) -> &str {
        match (self, restart) {
            (Self::Podman, "unless-stopped") => "always",
            (_, other) => other,
        }
    }

    /// Whether a container with this restart policy that ended and stays down was stopped by
    /// somebody. Podman says so itself (`StoppedByUser`); Docker doesn't, but its daemon starts
    /// these again after anything else.
    pub(crate) fn ends_only_when_stopped(self, restart: &str) -> bool {
        self == Self::Docker && matches!(restart, "always" | "unless-stopped")
    }

    /// Whether it says `restarting` between two starts of a container that keeps failing, and `exited`
    /// only of one that nothing starts again. Podman says `exited` of both.
    pub(crate) fn says_restarting(self) -> bool {
        self == Self::Docker
    }

    /// The `info` template for the directory images, containers and volumes are kept under.
    pub(crate) fn storage_template(self) -> &'static str {
        match self {
            Self::Podman => "{{.Store.GraphRoot}}",
            Self::Docker => "{{.DockerRootDir}}",
        }
    }

    /// The lists that together name every image a person can see. Docker 29 leaves untagged
    /// images out of the plain one, and `--all` would add the layers of old builds.
    pub(crate) fn image_lists(self) -> &'static [&'static [&'static str]] {
        const PLAIN: &[&str] = &["images", "--quiet", "--no-trunc"];
        match self {
            Self::Podman => &[PLAIN],
            Self::Docker => &[PLAIN, &["images", "--quiet", "--no-trunc", "--filter", "dangling=true"]],
        }
    }

    /// Podman refuses a format together with `--verbose`, so there it is a table.
    pub(crate) fn volume_sizes(self) -> &'static [&'static str] {
        match self {
            Self::Podman => &["system", "df", "--verbose"],
            Self::Docker => &["system", "df", "--verbose", "--format", "{{json .Volumes}}"],
        }
    }

    pub(crate) fn parse_volume_sizes(self, output: &str) -> BTreeMap<String, u64> {
        match self {
            Self::Podman => output
                .lines()
                .skip_while(|line| !line.starts_with("VOLUME NAME"))
                .skip(1)
                .filter_map(|line| {
                    let mut words = line.split_whitespace();
                    let (name, size) = (words.next()?, words.nth(1)?);
                    Some((name.to_owned(), parse_size(size)?))
                })
                .collect(),
            Self::Docker => serde_json::from_str::<Vec<DockerVolumeSize>>(output)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|volume| Some((volume.name, parse_size(&volume.size)?)))
                .collect(),
        }
    }

    /// The start of a `cp` out of a container. Podman copies what a link leads to anyway; Docker
    /// copies the link itself unless it is told.
    pub(crate) fn copy_out(self) -> &'static [&'static str] {
        match self {
            Self::Podman => &["cp"],
            Self::Docker => &["cp", "--follow-link"],
        }
    }

    /// How `run` is told to use the image with this ID. A bare one could also be a name on Docker.
    pub fn image_reference(self, id: &str) -> String {
        match self {
            Self::Podman => id.to_owned(),
            Self::Docker => format!("sha256:{id}"),
        }
    }

    /// Whether a failed `rmi` or `image inspect` failed only because the image is gone already.
    pub(crate) fn no_such_image(self, stderr: &str) -> bool {
        let stderr = stderr.to_ascii_lowercase();
        match self {
            Self::Podman => stderr.contains("image not known"),
            Self::Docker => stderr.contains("no such image"),
        }
    }

    /// Whether a failed `volume inspect` failed only because there is no such volume.
    pub(crate) fn no_such_volume(self, stderr: &str) -> bool {
        stderr.to_ascii_lowercase().contains("no such volume")
    }

    /// Prints the platform the engine runs containers for, such as `linux/arm64`.
    pub(crate) fn platform(self) -> &'static [&'static str] {
        match self {
            Self::Podman => &["version", "--format", "{{.Client.OsArch}}"],
            Self::Docker => &["version", "--format", "{{.Server.Os}}/{{.Server.Arch}}"],
        }
    }

    /// Whether a failed `inspect` failed only because there is no such container.
    pub(crate) fn no_such_container(self, stderr: &str) -> bool {
        stderr.to_ascii_lowercase().contains("no such container")
    }

    /// Whether a container did not start for something its machine lacks, whatever its image: a free
    /// port, room or memory.
    pub fn is_the_machines_fault(self, stderr: &str) -> bool {
        let stderr = stderr.to_ascii_lowercase();

        [
            "address already in use",
            "port is already allocated",
            "no space left on device",
            "cannot allocate memory",
        ]
        .iter()
        .any(|lack| stderr.contains(lack))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct DockerVolumeSize {
    name: String,
    #[serde(default)]
    size: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docker_gets_an_alias_per_network_and_a_bare_entrypoint() {
        assert_eq!(
            Runtime::Docker.networks(&["blog", "project"], "web"),
            [
                "--network",
                "name=blog,alias=web",
                "--network",
                "name=project,alias=web"
            ]
        );
        assert_eq!(
            Runtime::Podman.networks(&["blog"], "web"),
            ["--network", "blog", "--network-alias", "web"]
        );

        let entrypoint = ["sh".to_owned(), "-c".to_owned()];
        assert_eq!(
            Runtime::Docker.entrypoint(&entrypoint),
            (vec!["--entrypoint".to_owned(), "sh".to_owned()], vec!["-c".to_owned()])
        );
        assert_eq!(Runtime::Podman.entrypoint(&entrypoint).0[1], r#"["sh","-c"]"#);
    }

    #[test]
    fn each_engine_says_an_image_is_gone_its_own_way() {
        assert!(Runtime::Podman.no_such_image("Error: 3f2a: image not known"));
        assert!(Runtime::Docker.no_such_image("Error response from daemon: No such image: 3f2a"));
        assert!(!Runtime::Docker.no_such_image(
            "Error response from daemon: conflict: unable to delete 3f2a (must be forced) - image is being used by stopped container 9e8d"
        ));
        assert!(!Runtime::Podman.no_such_image("Error: image used by 9e8d: image is in use by a container"));
    }

    #[test]
    fn podman_changes_a_restart_policy_since_5_1() {
        for (version, can) in [
            ("4.9.3", false),
            ("5.0.3", false),
            ("5.1.0", true),
            ("5.4.2-dev", true),
            ("6.2.1\n", true),
            ("", false),
        ] {
            assert_eq!(Runtime::Podman.can_change_restart(version), can, "{version}");
        }
        assert!(Runtime::Docker.can_change_restart("25.0.1"));
    }

    #[test]
    fn both_engines_say_a_container_is_gone() {
        assert!(Runtime::Podman.no_such_container(r#"Error: no such container "blog-web""#));
        assert!(Runtime::Docker.no_such_container("Error response from daemon: No such container: blog-web"));
        assert!(!Runtime::Podman.no_such_container("ssh: connect to host 10.0.0.1 port 22: Connection refused"));
    }

    #[test]
    fn only_docker_has_to_tolerate_a_network_that_exists() {
        assert!(Runtime::Docker.create_network("blog", None).may_fail);
        assert!(!Runtime::Podman.create_network("blog", None).may_fail);
        assert_eq!(
            Runtime::Docker.create_volume("data", "a=b").args,
            ["volume", "create", "--label", "a=b", "data"]
        );
    }
}
