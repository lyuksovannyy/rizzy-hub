//! What a machine's engine holds: every container with its details, images and volumes, read
//! the same way from Podman and Docker. Nothing here ever calls an engine's `prune`.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Deserializer, Serialize};

use crate::compose::STACK_LABEL;
use crate::containers::{bare_id, check_name, published};
use crate::database::DATABASE_LABEL;
use crate::{Containers, OpsError, Result, Runtime, archive, garage, proxy};

/// Adding up volume sizes reads every file in them.
const SIZE_TIMEOUT: Duration = Duration::from_secs(20);

/// Podman's own label on what a systemd unit started.
const UNIT_LABEL: &str = "PODMAN_SYSTEMD_UNIT";

/// Exit codes of a container that was told to stop: the signal it ended by, plus 128.
pub(crate) const STOPPED_BY_SIGNAL: [i64; 3] = [130, 137, 143];

/// A container its policy started again less than this many seconds ago passes for one that can't
/// stay up. Podman never says `restarting`: in a loop it is up or ended in turn.
const RESTARTED_JUST_NOW: i64 = 60;

/// How much of a health check's last answer is worth showing.
const MAX_HEALTH_OUTPUT: usize = 500;

/// A container with everything `inspect` says that helps to run it. Environment values stay
/// behind: only the names leave this crate, because the values are where the passwords are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ContainerDetails {
    pub id: String,
    pub name: String,
    pub image: String,
    pub image_id: String,
    /// The engine's own word: `running`, `exited`, `created`, `paused`…
    pub state: String,
    pub exit_code: i64,
    /// Ended because somebody stopped it, whatever its program made of that.
    pub stopped: bool,
    pub out_of_memory: bool,
    /// Why the engine could not start it.
    pub error: String,
    /// `healthy`, `unhealthy` or `starting`, for a container with a health check.
    pub health: Option<String>,
    /// What the health check printed last.
    pub health_output: Option<String>,
    pub created: Option<String>,
    pub started: Option<String>,
    pub finished: Option<String>,
    pub restarts: i64,
    pub restart_policy: String,
    /// Entrypoint and command as one list.
    pub command: Vec<String>,
    pub env: Vec<String>,
    pub mounts: Vec<Mount>,
    pub networks: Vec<Network>,
    pub ports: Vec<String>,
    /// Not for the pages: a label can hold a password hash.
    #[serde(skip)]
    pub labels: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Mount {
    /// `volume`, `bind`, `tmpfs`…
    pub kind: String,
    /// The volume's name, or the path on the machine.
    pub source: String,
    pub target: String,
    pub read_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Network {
    pub name: String,
    pub address: Option<String>,
}

/// An image with the names it goes by.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Image {
    pub id: String,
    /// `repository:tag`; none for an image a newer build or pull took the name from.
    pub tags: Vec<String>,
    /// Repositories it was pulled from, which an untagged image still remembers.
    pub repositories: Vec<String>,
    /// What registries call it: the digest of the image, of its index, or both.
    #[serde(skip)]
    pub digests: Vec<String>,
    /// Layers shared with other images count in each of them.
    pub size: u64,
    pub created: Option<String>,
    #[serde(skip)]
    pub labels: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Volume {
    pub name: String,
    pub driver: String,
    pub created: Option<String>,
    /// Named by the engine, for a container that asked for a volume without naming one.
    pub anonymous: bool,
    #[serde(skip)]
    pub labels: BTreeMap<String, String>,
}

/// Which of the hub's own parts a container or volume is, such as `rizzy-proxy`. The hub's
/// installers create them, and they are never stopped, removed or deleted from the panel, on any
/// machine. A renamed container is still known by its unit, and a service or database of the
/// owner's is never one, whatever its name starts with.
pub fn hubs_part<'a>(name: &'a str, labels: &'a BTreeMap<String, String>) -> Option<&'a str> {
    if labels.contains_key(STACK_LABEL) || labels.contains_key(DATABASE_LABEL) {
        return None;
    }
    let unit = labels.get(UNIT_LABEL).and_then(|unit| unit.strip_suffix(".service"));

    unit.into_iter().chain([name]).find(|name| {
        matches!(*name, "rizzy-hub" | "rizzy-mariadb" | "rizzy-proxy" | "rizzy-dns")
            || name.starts_with("rizzy-hub-")
            || name.starts_with("rizzy-s3-")
    })
}

impl ContainerDetails {
    /// The state as the panel names it, and what to add to it. A container that ended by
    /// itself with an error is `failed`; one that was stopped is `exited`.
    pub fn condition(&self) -> (&str, Option<String>) {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();

        self.condition_at(now.as_secs() as i64)
    }

    fn condition_at(&self, now: i64) -> (&str, Option<String>) {
        if self.restarted_just_now(now) {
            return ("restarting", None);
        }

        match (self.state.as_str(), self.health.as_deref()) {
            ("running", Some("unhealthy")) => ("unhealthy", None),
            // Its health check has not passed yet.
            ("running", Some("starting")) => ("starting", None),
            ("exited" | "stopped", _) if self.stopped => ("exited", None),
            ("exited" | "stopped", _) if self.out_of_memory => ("failed", Some("out of memory".into())),
            ("exited" | "stopped", _) if self.exit_code != 0 && !STOPPED_BY_SIGNAL.contains(&self.exit_code) => {
                ("failed", Some(format!("exit code {}", self.exit_code)))
            }
            ("exited" | "stopped", _) => ("exited", None),
            ("created" | "configured" | "initialized", _) if !self.error.is_empty() => {
                ("failed", Some("could not start".into()))
            }
            ("created" | "configured" | "initialized", _) => ("created", None),
            (state, _) => (state, None),
        }
    }

    fn restarted_just_now(&self, now: i64) -> bool {
        let is_recent = |moment: &Option<String>| {
            let at = moment.as_deref().and_then(unix_seconds);
            at.is_some_and(|at| now - at < RESTARTED_JUST_NOW)
        };

        self.restarts > 0
            && match self.state.as_str() {
                "running" => is_recent(&self.started),
                "exited" | "stopped" => {
                    let starts_again = matches!(self.restart_policy.as_str(), "always" | "unless-stopped");
                    starts_again && !self.stopped && self.error.is_empty() && is_recent(&self.finished)
                }
                // Between the end of one run and the start of the next.
                "configured" | "initialized" => self.error.is_empty(),
                _ => false,
            }
    }

    pub fn uses_volume(&self, volume: &str) -> bool {
        self.mounts
            .iter()
            .any(|mount| mount.kind == "volume" && mount.source == volume)
    }
}

impl Image {
    /// Whether the hub or one of its parts runs on this image. While a unit restarts no
    /// container holds it, so it would look unused. MariaDB counts on the hub's machine only.
    pub fn is_hubs_own(&self, hub_machine: bool) -> bool {
        self.repositories
            .iter()
            .map(String::as_str)
            .chain(self.tags.iter().map(|tag| repository(tag)))
            .any(|name| name.ends_with("/rizzy-hub"))
            || self.tags.iter().any(|tag| {
                [proxy::IMAGE, proxy::DNS_IMAGE, garage::IMAGE, archive::HELPER_IMAGE].contains(&tag.as_str())
                    || (hub_machine && tag == "docker.io/library/mariadb:11")
            })
    }

    /// Why this image can't be deleted, or `None` when nothing speaks against it.
    pub fn kept_because(&self, containers: &[ContainerDetails], hub_machine: bool) -> Option<String> {
        let users: Vec<&str> = containers
            .iter()
            .filter(|container| container.image_id == self.id)
            .map(|container| container.name.as_str())
            .collect();

        match users.as_slice() {
            [] if self.is_hubs_own(hub_machine) => Some("Rizzy Hub runs on it.".into()),
            // The engines delete such an image by ID only when forced, which the hub never does.
            [] if self.tags.len() > 1 => Some(format!("It has {} names.", self.tags.len())),
            [] => None,
            [one] => Some(format!("{one} uses it.")),
            [one, rest @ ..] => Some(format!("{one} and {} more use it.", rest.len())),
        }
    }
}

/// `repository:tag` without the tag; a port in the registry's address isn't one.
fn repository(reference: &str) -> &str {
    match reference.rsplit_once(':') {
        Some((name, tag)) if !tag.contains('/') => name,
        _ => reference,
    }
}

impl Containers {
    /// Every container on the machine with its details, running or not.
    pub async fn details(&self) -> Result<Vec<ContainerDetails>> {
        let ids = self.run(&["ps", "--all", "--quiet", "--no-trunc"]).await?;

        self.inspected(&["inspect", "--type", "container"], &ids, parse_details)
            .await
    }

    /// The containers of a deployed stack with their details, running or not.
    pub async fn stack_details(&self, stack: &str) -> Result<Vec<ContainerDetails>> {
        check_name(stack)?;
        let filter = format!("label={STACK_LABEL}={stack}");
        let ids = self
            .run(&["ps", "--all", "--quiet", "--no-trunc", "--filter", &filter])
            .await?;

        self.inspected(&["inspect", "--type", "container"], &ids, parse_details)
            .await
    }

    /// One container, by name or ID.
    pub async fn detail(&self, name: &str) -> Result<ContainerDetails> {
        check_name(name)?;
        let json = self.run(&["inspect", "--type", "container", name]).await?;

        parse_details(&json, self.runtime().program())?
            .into_iter()
            .next()
            .ok_or_else(|| OpsError::Invalid {
                what: "container name",
                value: name.to_owned(),
            })
    }

    pub async fn images(&self) -> Result<Vec<Image>> {
        let mut ids = String::new();
        for list in self.runtime().image_lists() {
            ids.push_str(&self.run(list).await?);
        }

        self.inspected(&["image", "inspect"], &ids, parse_images).await
    }

    pub async fn volumes(&self) -> Result<Vec<Volume>> {
        let names = self.run(&["volume", "ls", "--quiet"]).await?;

        self.inspected(&["volume", "inspect"], &names, parse_volumes).await
    }

    /// The bytes in each volume. Slow on a large one, so callers show the list without it
    /// when it fails.
    pub async fn volume_sizes(&self) -> Result<BTreeMap<String, u64>> {
        let args = self.runtime().volume_sizes();
        let output = tokio::time::timeout(SIZE_TIMEOUT, self.run(args))
            .await
            .map_err(|_| OpsError::TimedOut {
                program: self.runtime().program().into(),
            })??;

        Ok(self.runtime().parse_volume_sizes(&output))
    }

    /// Deletes a volume and what is in it, unless a container uses it. Never forced.
    pub async fn remove_volume(&self, name: &str) -> Result<()> {
        check_name(name)?;

        self.run(&["volume", "rm", name]).await.map(drop)
    }

    /// Inspects what a `--quiet` list named. Something removed between the two calls makes the
    /// engine fail but still print the rest, which is the right answer.
    async fn inspected<T>(
        &self,
        command: &[&str],
        listed: &str,
        parse: fn(&str, &'static str) -> Result<Vec<T>>,
    ) -> Result<Vec<T>> {
        // An image is listed once for each of its names.
        let names: BTreeSet<&str> = listed.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
        if names.is_empty() {
            return Ok(Vec::new());
        }
        let names: Vec<&str> = names.into_iter().collect();
        let output = self.exec(&[command, names.as_slice()].concat()).await?;
        let program = self.runtime().program();

        match parse(&String::from_utf8_lossy(&output.stdout), program) {
            Ok(found) => Ok(found),
            Err(_) if !output.status.success() => Err(OpsError::Failed {
                program: program.into(),
                stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
            }),
            Err(error) => Err(error),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawDetails {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    image: String,
    #[serde(default)]
    created: Option<String>,
    #[serde(default)]
    restart_count: i64,
    #[serde(default)]
    state: RawState,
    #[serde(default)]
    config: RawConfig,
    #[serde(default)]
    host_config: RawHostConfig,
    #[serde(default, deserialize_with = "or_default")]
    mounts: Vec<RawMount>,
    #[serde(default)]
    network_settings: RawNetworkSettings,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct RawState {
    status: String,
    exit_code: i64,
    #[serde(rename = "OOMKilled")]
    oom_killed: bool,
    /// Podman's.
    stopped_by_user: bool,
    error: String,
    started_at: Option<String>,
    finished_at: Option<String>,
    health: Option<RawHealth>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct RawHealth {
    status: String,
    #[serde(deserialize_with = "or_default")]
    log: Vec<RawProbe>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct RawProbe {
    output: String,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct RawConfig {
    image: String,
    #[serde(deserialize_with = "or_default")]
    labels: BTreeMap<String, String>,
    #[serde(deserialize_with = "or_default")]
    env: Vec<String>,
    #[serde(deserialize_with = "or_default")]
    entrypoint: Words,
    #[serde(deserialize_with = "or_default")]
    cmd: Vec<String>,
}

/// Podman 4 prints an entrypoint as one string, everything else as a list.
#[derive(Deserialize)]
#[serde(untagged)]
enum Words {
    List(Vec<String>),
    Line(String),
}

impl Default for Words {
    fn default() -> Self {
        Self::List(Vec::new())
    }
}

impl From<Words> for Vec<String> {
    fn from(words: Words) -> Self {
        match words {
            Words::List(list) => list,
            Words::Line(line) if line.is_empty() => Vec::new(),
            Words::Line(line) => vec![line],
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct RawHostConfig {
    restart_policy: RawRestartPolicy,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct RawRestartPolicy {
    name: String,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct RawMount {
    #[serde(rename = "Type")]
    kind: String,
    name: String,
    source: String,
    destination: String,
    #[serde(rename = "RW")]
    writable: bool,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct RawNetworkSettings {
    #[serde(deserialize_with = "or_default")]
    ports: crate::containers::PortMap,
    #[serde(deserialize_with = "or_default")]
    networks: BTreeMap<String, Option<RawNetwork>>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawNetwork {
    #[serde(rename = "IPAddress")]
    address: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawImage {
    id: String,
    #[serde(default, deserialize_with = "or_default")]
    repo_tags: Vec<String>,
    #[serde(default, deserialize_with = "or_default")]
    repo_digests: Vec<String>,
    #[serde(default)]
    created: Option<String>,
    #[serde(default)]
    size: u64,
    /// Where Podman puts them; Docker has them under `Config`.
    #[serde(default, deserialize_with = "or_default")]
    labels: BTreeMap<String, String>,
    #[serde(default, deserialize_with = "or_default")]
    config: RawConfig,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawVolume {
    name: String,
    #[serde(default)]
    driver: String,
    #[serde(default)]
    created_at: Option<String>,
    #[serde(default, deserialize_with = "or_default")]
    labels: BTreeMap<String, String>,
}

/// Both engines write `null` where they mean an empty list or map.
fn or_default<'de, D: Deserializer<'de>, T: Deserialize<'de> + Default>(value: D) -> std::result::Result<T, D::Error> {
    Ok(Option::deserialize(value)?.unwrap_or_default())
}

/// The seconds of `2026-12-27T19:50:13.67+01:00`, as both engines write a moment.
fn unix_seconds(moment: &str) -> Option<i64> {
    let number = |from: usize, to: usize| moment.get(from..to)?.parse::<i64>().ok();
    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    let time = number(11, 13)? * 3600 + number(14, 16)? * 60 + number(17, 19)?;
    let zone = moment
        .get(19..)?
        .trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let offset = match zone.as_bytes().first()? {
        b'Z' => 0,
        sign @ (b'+' | b'-') => {
            let (hours, minutes) = zone[1..].split_once(':')?;
            let seconds = hours.parse::<i64>().ok()? * 3600 + minutes.parse::<i64>().ok()? * 60;
            if *sign == b'-' { -seconds } else { seconds }
        }
        _ => return None,
    };
    // Counted from March, so that a leap day is the last of its year.
    let (year, month) = if month > 2 {
        (year, month - 3)
    } else {
        (year - 1, month + 9)
    };
    let days = year * 365 + year / 4 - year / 100 + year / 400 + (month * 153 + 2) / 5 + day - 719_469;

    Some(days * 86_400 + time - offset)
}

/// Year one is how the engines write "never".
fn moment(value: Option<String>) -> Option<String> {
    value.filter(|value| !value.is_empty() && !value.starts_with("0001-"))
}

fn parse<T: for<'de> Deserialize<'de>>(json: &str, program: &'static str) -> Result<Vec<T>> {
    serde_json::from_str(json).map_err(|error| OpsError::Parse {
        program: format!("{program} inspect"),
        message: error.to_string(),
    })
}

fn parse_details(json: &str, program: &'static str) -> Result<Vec<ContainerDetails>> {
    Ok(parse::<RawDetails>(json, program)?
        .into_iter()
        .map(|raw| {
            let health = raw.state.health.unwrap_or_default();
            let stopped = raw.state.stopped_by_user
                || raw.state.error.is_empty()
                    && Runtime::parse(program)
                        .is_some_and(|runtime| runtime.ends_only_when_stopped(&raw.host_config.restart_policy.name));
            let mut command: Vec<String> = raw.config.entrypoint.into();
            command.extend(raw.config.cmd);
            let mut env: Vec<String> = raw
                .config
                .env
                .iter()
                .map(|line| line.split('=').next().unwrap_or_default().to_owned())
                .collect();
            env.sort();

            ContainerDetails {
                name: raw.name.trim_start_matches('/').to_owned(),
                id: raw.id,
                image: raw.config.image,
                image_id: bare_id(&raw.image),
                state: raw.state.status.clone(),
                exit_code: raw.state.exit_code,
                stopped,
                out_of_memory: raw.state.oom_killed,
                // Podman keeps the last complaint, even "container is running", after a good start.
                error: if raw.state.status == "running" {
                    String::new()
                } else {
                    raw.state.error
                },
                health_output: health
                    .log
                    .last()
                    .map(|probe| probe.output.trim().chars().take(MAX_HEALTH_OUTPUT).collect())
                    .filter(|output: &String| !output.is_empty()),
                health: Some(health.status).filter(|status| !status.is_empty() && status != "none"),
                created: moment(raw.created),
                started: moment(raw.state.started_at),
                finished: moment(raw.state.finished_at),
                restarts: raw.restart_count,
                restart_policy: match raw.host_config.restart_policy.name {
                    name if name.is_empty() => "no".into(),
                    name => name,
                },
                command,
                env,
                mounts: raw
                    .mounts
                    .into_iter()
                    .map(|mount| Mount {
                        source: if mount.name.is_empty() {
                            mount.source
                        } else {
                            mount.name
                        },
                        kind: mount.kind,
                        target: mount.destination,
                        read_only: !mount.writable,
                    })
                    .collect(),
                networks: raw
                    .network_settings
                    .networks
                    .into_iter()
                    .map(|(name, network)| Network {
                        name,
                        address: network
                            .map(|network| network.address)
                            .filter(|address| !address.is_empty()),
                    })
                    .collect(),
                ports: published(raw.network_settings.ports),
                labels: raw.config.labels,
            }
        })
        .collect())
}

fn parse_images(json: &str, program: &'static str) -> Result<Vec<Image>> {
    Ok(parse::<RawImage>(json, program)?
        .into_iter()
        .map(|raw| {
            let (repositories, digests): (BTreeSet<String>, BTreeSet<String>) = raw
                .repo_digests
                .iter()
                .filter_map(|digest| digest.split_once('@'))
                .map(|(name, digest)| (name.to_owned(), digest.to_owned()))
                .unzip();

            Image {
                id: bare_id(&raw.id),
                tags: raw.repo_tags,
                repositories: repositories.into_iter().collect(),
                digests: digests.into_iter().collect(),
                size: raw.size,
                created: moment(raw.created),
                labels: if raw.labels.is_empty() {
                    raw.config.labels
                } else {
                    raw.labels
                },
            }
        })
        .collect())
}

/// Named by the engine, for a container that asked for a volume without naming one.
pub fn is_anonymous(volume: &str) -> bool {
    volume.len() == 64 && volume.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(crate) fn parse_volumes(json: &str, program: &'static str) -> Result<Vec<Volume>> {
    Ok(parse::<RawVolume>(json, program)?
        .into_iter()
        .map(|raw| Volume {
            anonymous: is_anonymous(&raw.name),
            name: raw.name,
            driver: raw.driver,
            created: moment(raw.created_at),
            labels: raw.labels,
        })
        .collect())
}

/// `160.7MB` as the engines print it: decimal units, rounded to a few digits.
pub(crate) fn parse_size(text: &str) -> Option<u64> {
    let text = text.trim();
    let split = text.find(|c: char| !c.is_ascii_digit() && c != '.')?;
    let (number, unit) = text.split_at(split);
    let factor = match unit.trim() {
        "B" => 1.0,
        "kB" | "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        _ => return None,
    };

    Some((number.parse::<f64>().ok()? * factor).round() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `inspect` of the same three containers on each engine, captured from real ones: a web
    /// container with a port, a volume and a health check, a job that failed, and one that was
    /// only created.
    const PODMAN_6: &str = include_str!("../tests/captures/podman-6.2-containers.json");
    const PODMAN_5: &str = include_str!("../tests/captures/podman-5.4-containers.json");
    const PODMAN_4: &str = include_str!("../tests/captures/podman-4.9-containers.json");
    const DOCKER: &str = include_str!("../tests/captures/docker-29-containers.json");

    const STACK: &str = "rizzy-probe-w9-containers";

    fn named<'a>(containers: &'a [ContainerDetails], name: &str) -> &'a ContainerDetails {
        let name = format!("{STACK}-{name}");
        containers.iter().find(|container| container.name == name).unwrap()
    }

    #[test]
    fn every_engine_describes_a_container_the_same_way() {
        for (engine, json) in [("podman 6", PODMAN_6), ("podman 5", PODMAN_5), ("docker", DOCKER)] {
            let containers = parse_details(json, "podman").unwrap();
            let web = named(&containers, "web");

            assert_eq!(web.condition(), ("running", None), "{engine}");
            assert_eq!(web.health.as_deref(), Some("healthy"), "{engine}");
            assert_eq!(web.image, "mirror.gcr.io/library/alpine:3", "{engine}");
            assert_eq!(web.image_id.len(), 64, "{engine}");
            assert_eq!(web.restart_policy, "unless-stopped", "{engine}");
            assert_eq!(web.command[..2], ["sh", "-c"], "{engine}");
            assert_eq!(web.labels["note"], "a,b=c", "{engine}");
            assert_eq!(web.networks[0].name, format!("{STACK}-net"), "{engine}");
            assert!(web.networks[0].address.is_some(), "{engine}");
            assert!(web.uses_volume(&format!("{STACK}-data")), "{engine}");
            assert_eq!(
                web.mounts[1],
                Mount {
                    kind: "bind".into(),
                    source: "/tmp".into(),
                    target: "/host".into(),
                    read_only: true
                },
                "{engine}"
            );
            assert_eq!(web.ports.len(), 2, "{engine}: {:?}", web.ports);
            assert!(web.ports[1].starts_with("127.0.0.1:"), "{engine}: {:?}", web.ports);

            let done = named(&containers, "done");
            assert_eq!(done.condition(), ("failed", Some("exit code 3".into())), "{engine}");
            assert_eq!(done.restart_policy, "no", "{engine}");
            assert_eq!(done.health, None, "{engine}");
            assert!(done.finished.is_some(), "{engine}");
        }
    }

    #[test]
    fn podman_4_writes_the_entrypoint_and_missing_values_its_own_way() {
        let containers = parse_details(PODMAN_4, "podman").unwrap();
        let web = named(&containers, "web");
        let done = named(&containers, "done");

        assert_eq!(web.command, ["sh -c", "while :; do sleep 1; done"]);
        assert_eq!(web.condition(), ("failed", Some("could not start".into())));
        assert!(web.error.contains("netavark"));
        assert_eq!(web.started, None);
        assert_eq!((done.restart_policy.as_str(), &done.health), ("no", &None));
        assert_eq!(done.command, ["sh", "-c", "exit 3"]);
    }

    #[test]
    fn environment_values_never_leave() {
        for json in [PODMAN_6, PODMAN_5, PODMAN_4, DOCKER] {
            let containers = parse_details(json, "podman").unwrap();
            assert!(json.contains("hunter2"));
            assert!(named(&containers, "web").env.contains(&"SECRET_TOKEN".to_owned()));
            let sent = serde_json::to_string(&containers).unwrap();
            assert!(!sent.contains("hunter2") && !sent.contains("rizzy.stack"));
        }
    }

    #[test]
    fn an_old_error_is_not_shown_on_a_container_that_runs() {
        let json = PODMAN_6.replace(r#""Error": "","#, r#""Error": "container is running","#);
        let containers = parse_details(&json, "podman").unwrap();

        assert_eq!(named(&containers, "web").error, "");
        assert_eq!(named(&containers, "done").error, "container is running");
    }

    #[test]
    fn a_stopped_container_did_not_fail() {
        let mut container = parse_details(PODMAN_6, "podman").unwrap().remove(0);
        container.state = "exited".into();

        container.exit_code = 143;
        assert_eq!(container.condition(), ("exited", None));
        container.out_of_memory = true;
        assert_eq!(container.condition(), ("failed", Some("out of memory".into())));

        container.state = "running".into();
        container.health = Some("unhealthy".into());
        assert_eq!(container.condition().0, "unhealthy");
        container.health = Some("starting".into());
        assert_eq!(container.condition(), ("starting", None));
        container.health = Some("healthy".into());
        assert_eq!(container.condition(), ("running", None));
    }

    #[test]
    fn a_podman_container_in_a_crash_loop_is_restarting() {
        const NOW: i64 = 1_798_397_420;
        // As Podman 6.2 tells of `--restart always` with `sleep 0.3; exit 1`.
        let looped = |state: &str, started: &str, finished: &str| {
            let mut raw: serde_json::Value = serde_json::from_str(PODMAN_6).unwrap();
            let all = raw.as_array_mut().unwrap();
            all.retain(|container| container["State"]["ExitCode"] == 3);
            all[0]["RestartCount"] = 16.into();
            all[0]["HostConfig"]["RestartPolicy"]["Name"] = "always".into();
            all[0]["State"]["Status"] = state.into();
            all[0]["State"]["StartedAt"] = started.into();
            all[0]["State"]["FinishedAt"] = finished.into();
            parse_details(&raw.to_string(), "podman").unwrap().remove(0)
        };
        let (start, end) = (
            "2026-12-27T19:50:13.673021952+01:00",
            "2026-12-27T19:50:13.510650135+01:00",
        );

        for state in ["running", "stopped", "exited", "initialized"] {
            let mut container = looped(state, start, end);
            assert_eq!(container.condition_at(NOW), ("restarting", None), "{state}");
            // Its first check has no answer yet, which says less.
            container.health = Some("starting".into());
            assert_eq!(container.condition_at(NOW).0, "restarting", "{state}");
            container.restarts = 0;
            assert_ne!(container.condition_at(NOW).0, "restarting", "{state}");
        }
        assert_eq!(looped("running", start, end).condition_at(NOW + 60), ("running", None));
        assert_eq!(looped("stopped", start, end).condition_at(NOW + 60).0, "failed");
        let mut by_hand = looped("stopped", start, end);
        by_hand.stopped = true;
        assert_eq!(by_hand.condition_at(NOW), ("exited", None));
    }

    #[test]
    fn a_moment_is_read_in_any_zone() {
        assert_eq!(unix_seconds("2026-12-27T19:50:13.673021952+01:00"), Some(1_798_397_413));
        assert_eq!(unix_seconds("2026-12-27T18:50:13Z"), Some(1_798_397_413));
        assert_eq!(unix_seconds("2026-12-27T13:20:13.1-05:30"), Some(1_798_397_413));
        assert_eq!(unix_seconds("2024-02-29T00:00:00Z"), Some(1_709_164_800));
        assert_eq!(unix_seconds("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(unix_seconds("yesterday"), None);
    }

    #[test]
    fn a_container_that_was_stopped_did_not_fail_whatever_it_exits_with() {
        let ended = |json: &str, program, by_user: bool, policy: &str, error: &str| {
            let mut raw: serde_json::Value = serde_json::from_str(json).unwrap();
            let all = raw.as_array_mut().unwrap();
            all.retain(|container| container["State"]["ExitCode"] == 3);
            all[0]["HostConfig"]["RestartPolicy"]["Name"] = policy.into();
            all[0]["State"]["Error"] = error.into();
            if by_user {
                all[0]["State"]["StoppedByUser"] = true.into();
            }
            parse_details(&raw.to_string(), program).unwrap()[0]
                .condition()
                .0
                .to_owned()
        };

        assert_eq!(ended(PODMAN_6, "podman", true, "no", ""), "exited");
        assert_eq!(ended(PODMAN_6, "podman", false, "always", ""), "failed");
        assert_eq!(ended(DOCKER, "docker", false, "unless-stopped", ""), "exited");
        assert_eq!(
            ended(DOCKER, "docker", false, "always", "port is already allocated"),
            "failed"
        );
        assert_eq!(ended(DOCKER, "docker", false, "on-failure", ""), "failed");
    }

    #[test]
    fn images_come_with_their_names_from_both_engines() {
        let podman = parse_images(include_str!("../tests/captures/podman-5.4-images.json"), "podman").unwrap();
        let untagged = podman.iter().find(|image| image.tags.is_empty()).unwrap();
        let alpine = podman.iter().find(|image| !image.tags.is_empty()).unwrap();
        assert_eq!(alpine.tags, ["localhost/two:1", "mirror.gcr.io/library/alpine:3"]);
        assert_eq!(alpine.size, 8_761_441);
        assert_eq!(untagged.kept_because(&[], true), None);
        assert_eq!(alpine.kept_because(&[], true).unwrap(), "It has 2 names.");

        let docker = parse_images(include_str!("../tests/captures/docker-29-images.json"), "docker").unwrap();
        let mariadb = docker
            .iter()
            .find(|image| image.tags.contains(&"mariadb:11".to_owned()))
            .unwrap();
        assert!(!mariadb.id.contains(':'));
        assert_eq!(mariadb.repositories, ["mariadb"]);
        assert!(!mariadb.digests.is_empty() && mariadb.digests.iter().all(|digest| digest.starts_with("sha256:")));
        assert!(docker.iter().any(|image| image.tags.is_empty()));
    }

    #[test]
    fn an_image_is_kept_while_any_container_was_made_from_it() {
        let containers = parse_details(PODMAN_6, "podman").unwrap();
        let mut image = Image {
            id: containers[0].image_id.clone(),
            tags: vec!["mirror.gcr.io/library/alpine:3".into()],
            repositories: Vec::new(),
            digests: Vec::new(),
            size: 1,
            created: None,
            labels: BTreeMap::new(),
        };

        assert!(
            image
                .kept_because(&containers, true)
                .unwrap()
                .ends_with("and 2 more use it.")
        );
        image.id = "0".repeat(64);
        assert_eq!(image.kept_because(&containers, true), None);
    }

    #[test]
    fn what_the_hub_runs_on_is_its_own() {
        for name in [
            "rizzy-hub",
            "rizzy-hub-scheduler",
            "rizzy-hub-storage",
            "rizzy-mariadb",
            "rizzy-proxy",
            "rizzy-dns",
            "rizzy-s3-main",
        ] {
            assert_eq!(hubs_part(name, &BTreeMap::new()), Some(name));
        }
        for name in [
            "grafana",
            "rizzy-proxy-x7k2p9-web",
            "my-rizzy-hub",
            "rizzy-hubble",
            "rizzy-t3-1",
        ] {
            assert_eq!(hubs_part(name, &BTreeMap::new()), None);
        }

        let labelled = |label: &str, value: &str| BTreeMap::from([(label.to_owned(), value.to_owned())]);
        assert_eq!(
            hubs_part("old-proxy", &labelled(UNIT_LABEL, "rizzy-proxy.service")),
            Some("rizzy-proxy")
        );
        assert_eq!(hubs_part("shop", &labelled(UNIT_LABEL, "shop.service")), None);
        for label in [STACK_LABEL, DATABASE_LABEL] {
            assert_eq!(
                hubs_part("rizzy-s3-docs-x7k2p9-web", &labelled(label, "rizzy-s3-docs-x7k2p9")),
                None
            );
        }

        let image = |tags: &[&str], repositories: &[&str]| Image {
            id: "0".repeat(64),
            tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
            repositories: repositories.iter().map(|name| (*name).to_owned()).collect(),
            digests: Vec::new(),
            size: 1,
            created: None,
            labels: BTreeMap::new(),
        };
        assert!(image(&["ghcr.io/someone/rizzy-hub:latest"], &[]).is_hubs_own(false));
        // An update took its tag away...
        assert!(image(&[], &["ghcr.io/someone/rizzy-hub"]).is_hubs_own(false));
        assert!(image(&[proxy::IMAGE], &[]).is_hubs_own(false));
        assert!(image(&[archive::HELPER_IMAGE], &[]).is_hubs_own(false));
        assert!(image(&["docker.io/library/mariadb:11"], &[]).is_hubs_own(true));
        assert!(!image(&["docker.io/library/mariadb:11"], &[]).is_hubs_own(false));
        assert!(!image(&["localhost:5000/shop:1"], &["localhost:5000/shop"]).is_hubs_own(true));
    }

    #[test]
    fn volumes_come_with_their_labels_and_sizes() {
        let podman = parse_volumes(include_str!("../tests/captures/podman-6.2-volumes.json"), "podman").unwrap();
        let docker = parse_volumes(include_str!("../tests/captures/docker-29-volumes.json"), "docker").unwrap();
        for volume in [&podman[0], &docker[0]] {
            assert_eq!(volume.name, format!("{STACK}-data"));
            assert_eq!(volume.labels["rizzy.stack"], STACK);
            assert!(!volume.anonymous);
        }
        assert!(podman[1].anonymous);

        let sizes = Runtime::Podman.parse_volume_sizes(include_str!("../tests/captures/podman-6.2-df.txt"));
        assert_eq!(sizes[&podman[1].name], 190_400);
        assert_eq!(sizes[&podman[0].name], 0);
        let sizes = Runtime::Docker.parse_volume_sizes(include_str!("../tests/captures/docker-29-volume-sizes.json"));
        assert_eq!(sizes[&docker[0].name], 0);
    }

    #[test]
    fn sizes_are_read_back_from_what_engines_print() {
        assert_eq!(parse_size("0B"), Some(0));
        assert_eq!(parse_size("190.4kB"), Some(190_400));
        assert_eq!(parse_size("1.171GB"), Some(1_171_000_000));
        assert_eq!(parse_size("N/A"), None);
        assert_eq!(parse_size(""), None);
    }
}
