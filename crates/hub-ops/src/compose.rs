//! A practical subset of the Compose file format, turned into plain `podman` commands.
//!
//! There is no `podman compose` here on purpose: it shells out to a separate provider
//! (docker-compose or podman-compose) that a server may not have, and it would hide the
//! volumes the hub needs to know about for backups. Every service becomes one container on a
//! network named after the stack, reachable from its siblings by its Compose name. What replaces
//! which container, and when, is `rollout`'s to say.

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

use serde::Serialize;
use serde_norway::{Mapping, Value};

use crate::database::Engine;
use crate::health::{Check, Health, Until, WAIT_CAP, Wait};
use crate::labels::{ICON_LABEL, NAME_LABEL, UPDATE_LABEL};
use crate::steady::PATIENCE;
use crate::{OpsError, Result, Runtime, is_valid_name, run_env};

use crate::labels::RESERVED;
pub use crate::labels::{SERVICE_LABEL, STACK_LABEL};

pub(crate) const PULL_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const STEP_TIMEOUT: Duration = Duration::from_secs(2 * 60);
pub(crate) const BUILD_TIMEOUT: Duration = Duration::from_secs(60 * 60);

/// Keys that are understood, or deliberately and harmlessly dropped.
const SUPPORTED: &[&str] = &[
    "image",
    "build",
    "command",
    "entrypoint",
    "environment",
    "ports",
    "volumes",
    "restart",
    "depends_on",
    "labels",
    "working_dir",
    "user",
    "container_name",
    "networks",
    "healthcheck",
];

#[derive(Debug, Clone, Serialize)]
pub struct Stack {
    pub name: String,
    pub services: Vec<StackService>,
    pub volumes: Vec<Volume>,
    pub warnings: Vec<String>,
    /// Networks every container joins besides the stack's own, such as the project network
    /// its databases are on. Created if missing and never removed with the stack.
    pub shared_networks: Vec<String>,
    /// Names every container resolves without DNS, as `(name, address)`: the hub's
    /// WireGuard-only domains, which no server's own resolver knows.
    pub extra_hosts: Vec<(String, String)>,
    /// The engine on the machine the stack is deployed to, which shapes a few of the commands.
    pub runtime: Runtime,
}

/// What `Stack::likeness` finds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Likeness {
    /// `newer` are the hub's names it can't resolve.
    Same {
        newer: BTreeSet<String>,
    },
    /// Only where these names lead is different.
    Misled {
        names: BTreeSet<String>,
    },
    Other,
}

/// How a service's image is built from the repository its Compose file came from. Paths are
/// relative to the Compose file until `Stack::locate_builds` pins them on the target machine.
#[derive(Debug, Clone, Serialize)]
pub struct Build {
    pub context: String,
    pub dockerfile: Option<String>,
    pub args: Vec<(String, String)>,
    pub target: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StackService {
    pub name: String,
    pub image: String,
    /// What names an image the machine already has, by its ID, and runs in place of `image`:
    /// never pulled and never built.
    pub pinned: Option<String>,
    pub build: Option<Build>,
    pub command: Vec<String>,
    pub entrypoint: Option<Vec<String>>,
    pub env: Vec<(String, String)>,
    pub ports: Vec<String>,
    pub mounts: Vec<String>,
    pub restart: String,
    pub depends_on: Vec<Dependency>,
    /// `None` leaves the image's own check, if it has one, as it is.
    pub health: Option<Health>,
    pub labels: Vec<(String, String)>,
    pub working_dir: Option<String>,
    pub user: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Dependency {
    pub service: String,
    pub condition: Condition,
}

/// What a service waits for before it starts, from `depends_on`'s long form. The list form
/// means `Started`: order only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Condition {
    ServiceStarted,
    ServiceHealthy,
    ServiceCompletedSuccessfully,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum VolumeKind {
    /// A Podman volume the stack owns. These are the service's data, and what backups cover.
    Named,
    /// A volume created outside the stack, used as is.
    External,
    /// A host path. Never covered by backups.
    Bind,
}

#[derive(Debug, Clone, Serialize)]
pub struct Volume {
    pub service: String,
    pub kind: VolumeKind,
    /// The Podman volume name, or the host path for a bind mount.
    pub source: String,
    pub target: String,
}

/// One image a Docker server builds from a context sent over stdin: its daemon can't read a
/// folder the hub prepared, as Podman's `build` does.
#[derive(Debug, Clone)]
pub struct StreamedBuild {
    pub service: String,
    /// The folder of the repository that is the build context, `.` for all of it.
    pub context: String,
    pub args: Vec<String>,
}

/// One `podman` invocation of a deploy, stop or removal, run and logged one at a time.
#[derive(Debug, Clone)]
pub struct Step {
    pub title: String,
    pub args: Vec<String>,
    /// The environment of the container a `run` or `create` step makes. It holds secrets, and every
    /// process list shows arguments, so it reaches the engine on stdin.
    pub env: Vec<(String, String)>,
    pub timeout: Duration,
    /// Cleanup that may fail without failing the whole run, such as removing a network
    /// that is already gone.
    pub may_fail: bool,
    /// Set on a step that polls a container instead of running `args`.
    pub wait: Option<Wait>,
}

impl Step {
    pub(crate) fn new(title: impl Into<String>, args: Vec<String>) -> Self {
        Self {
            title: title.into(),
            args,
            env: Vec::new(),
            timeout: STEP_TIMEOUT,
            may_fail: false,
            wait: None,
        }
    }

    pub(crate) fn wait(wait: Wait) -> Self {
        Self {
            title: format!("{}: {}", wait.service, wait.until.waiting()),
            args: Vec::new(),
            env: Vec::new(),
            timeout: wait.limit,
            may_fail: false,
            wait: Some(wait),
        }
    }

    pub(crate) fn with_env(mut self, env: Vec<(String, String)>) -> Self {
        self.env = env;
        self
    }

    pub(crate) fn tolerant(mut self) -> Self {
        self.may_fail = true;
        self
    }
}

fn args<const N: usize>(items: [&str; N]) -> Vec<String> {
    items.into_iter().map(str::to_owned).collect()
}

impl StackService {
    /// What names its image on the machine.
    pub fn image_to_run(&self) -> &str {
        self.pinned.as_deref().unwrap_or(&self.image)
    }
}

impl Stack {
    /// Publishes every port that names no host address on `address` only, so a service is
    /// reached through WireGuard and the proxy rather than on every interface of its machine.
    pub fn bind_ports_to(&mut self, address: Ipv4Addr) {
        for service in &mut self.services {
            for port in &mut service.ports {
                *port = bound_port(port, address);
            }
        }
    }

    /// Whether every service's environment can be handed to its container without showing it to the
    /// machine's other users.
    pub fn check_environments(&self) -> Result<()> {
        self.services
            .iter()
            .try_for_each(|service| run_env::check(&service.env))
    }

    /// Parses a Compose file. `${VAR}` references are filled from `env`.
    pub fn parse(name: &str, yaml: &str, env: &BTreeMap<String, String>) -> Result<Self> {
        if !is_valid_name(name) {
            return Err(invalid("stack name", name));
        }

        let mut root: Value = serde_norway::from_str(yaml).map_err(|e| invalid("compose file", &e.to_string()))?;
        let mut warnings = Vec::new();
        interpolate_tree(&mut root, env, &mut warnings)?;

        let root = root
            .as_mapping()
            .ok_or_else(|| invalid("compose file", "expected a mapping"))?;
        let services = root
            .get("services")
            .and_then(Value::as_mapping)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| invalid("compose file", "it has no services"))?;
        let declared = declared_volumes(root.get("volumes"));

        let mut stack = Stack {
            name: name.to_owned(),
            services: Vec::new(),
            volumes: Vec::new(),
            warnings,
            shared_networks: Vec::new(),
            extra_hosts: Vec::new(),
            runtime: Runtime::default(),
        };

        for (key, body) in services {
            let service_name = scalar(key).unwrap_or_default();
            if !is_valid_name(&service_name) {
                return Err(invalid("service name", &service_name));
            }
            let body = body
                .as_mapping()
                .ok_or_else(|| invalid("service", &format!("{service_name} is not a mapping")))?;
            let service = stack.parse_service(&service_name, body, &declared, env)?;
            stack.services.push(service);
        }

        stack.services = in_start_order(std::mem::take(&mut stack.services))?;
        stack.refuse_waits_on_disabled_checks()?;
        stack.warn_about_restarting_one_offs();

        Ok(stack)
    }

    /// The Podman volumes a backup archives: the ones the stack owns, each once.
    pub fn backed_up_volumes(&self) -> Vec<String> {
        let owned: BTreeSet<&str> = self
            .volumes
            .iter()
            .filter(|v| v.kind == VolumeKind::Named)
            .map(|v| v.source.as_str())
            .collect();

        owned.into_iter().map(str::to_owned).collect()
    }

    /// What the Compose file calls a volume the stack owns: `data` for `wiki-ab12cd_data`. Also
    /// for one the file doesn't declare any more; None for another stack's.
    pub fn logical_name<'a>(&self, source: &'a str) -> Option<&'a str> {
        source
            .strip_prefix(self.name.as_str())?
            .strip_prefix('_')
            .filter(|name| !name.is_empty())
    }

    pub fn container_name(&self, service: &str) -> String {
        format!("{}-{service}", self.name)
    }

    fn refuse_waits_on_disabled_checks(&self) -> Result<()> {
        for service in &self.services {
            for dependency in &service.depends_on {
                let disabled = self
                    .services
                    .iter()
                    .any(|s| s.name == dependency.service && s.health == Some(Health::Disabled));
                if dependency.condition == Condition::ServiceHealthy && disabled {
                    return Err(invalid(
                        "depends_on",
                        &format!(
                            "{} waits for {} to be healthy, but its health check is disabled",
                            service.name, dependency.service
                        ),
                    ));
                }
            }
        }

        Ok(())
    }

    /// A service others wait on to finish would be started again once it has, unless it is
    /// told not to restart.
    fn warn_about_restarting_one_offs(&mut self) {
        let one_offs: BTreeSet<&str> = self
            .services
            .iter()
            .flat_map(|s| &s.depends_on)
            .filter(|d| d.condition == Condition::ServiceCompletedSuccessfully)
            .map(|d| d.service.as_str())
            .collect();
        let warnings: Vec<String> = self
            .services
            .iter()
            .filter(|s| {
                one_offs.contains(s.name.as_str()) && !(s.restart == "no" || s.restart.starts_with("on-failure"))
            })
            .map(|s| {
                format!(
                    "{}: others wait for it to finish, but restart: {} starts it again; use restart: \"no\"",
                    s.name, s.restart
                )
            })
            .collect();
        self.warnings.extend(warnings);
    }

    fn parse_service(
        &mut self,
        name: &str,
        body: &Mapping,
        declared: &BTreeMap<String, Option<String>>,
        env: &BTreeMap<String, String>,
    ) -> Result<StackService> {
        let ignored: Vec<String> = body
            .keys()
            .filter_map(scalar)
            .filter(|key| !SUPPORTED.contains(&key.as_str()))
            .collect();
        if !ignored.is_empty() {
            self.warnings
                .push(format!("{name}: ignored unsupported keys: {}", ignored.join(", ")));
        }

        let build = body.get("build").map(|b| self.build(name, b, env)).transpose()?;
        let image = match (body.get("image").and_then(scalar).filter(|i| !i.is_empty()), &build) {
            (Some(image), _) => image,
            (None, Some(_)) => format!("localhost/{}-{name}:latest", self.name),
            (None, None) => return Err(invalid("service", &format!("{name} has no image"))),
        };
        if image.starts_with('-') || image.chars().any(char::is_whitespace) {
            return Err(invalid("image", &image));
        }

        let mut mounts = Vec::new();
        for volume in list(body.get("volumes")) {
            let (mount, volume) = self.mount(name, volume, declared)?;
            if volume.is_none() {
                self.warnings.push(format!(
                    "{name} keeps data in an unnamed volume at {mount}. It is deleted with the old container: give it a name under volumes."
                ));
            }
            mounts.push(mount);
            self.volumes.extend(volume);
        }

        let restart = body
            .get("restart")
            .and_then(scalar)
            .unwrap_or_else(|| "unless-stopped".to_owned());
        let restart_ok = matches!(restart.as_str(), "no" | "always" | "unless-stopped")
            || restart
                .strip_prefix("on-failure")
                .is_some_and(|rest| rest.is_empty() || rest[1..].parse::<u32>().is_ok() && rest.starts_with(':'));
        if !restart_ok {
            return Err(invalid("restart policy", &restart));
        }
        if restart.starts_with("on-failure") {
            self.warnings.push(format!(
                "{name}: restart: {restart} doesn't come back after a reboot; use unless-stopped for that"
            ));
        }

        Ok(StackService {
            name: name.to_owned(),
            image,
            pinned: None,
            build,
            command: command(body.get("command"))?,
            entrypoint: body.get("entrypoint").map(|e| command(Some(e))).transpose()?,
            env: environment(body.get("environment"), env),
            ports: ports(name, body.get("ports"))?,
            mounts,
            restart,
            depends_on: depends_on(name, body.get("depends_on"))?,
            health: self.health(name, body.get("healthcheck"))?,
            labels: self.labels(name, body.get("labels")),
            working_dir: body.get("working_dir").and_then(scalar),
            user: body.get("user").and_then(scalar),
        })
    }

    /// The labels a person wrote. The hub finds its containers by its own ones, so those are left out.
    fn labels(&mut self, service: &str, value: Option<&Value>) -> Vec<(String, String)> {
        let (reserved, labels): (Vec<_>, Vec<_>) = pairs(value)
            .into_iter()
            .partition(|(key, _)| RESERVED.contains(&key.as_str()));
        self.warnings.extend(
            reserved
                .iter()
                .map(|(key, _)| format!("{service}: the label {key} belongs to the hub and is ignored")),
        );
        self.warnings.extend(
            labels
                .iter()
                .filter(|(key, value)| {
                    key == UPDATE_LABEL && !matches!(value.trim(), "true" | "patch" | "false" | "")
                })
                .map(|(_, value)| {
                    format!("{service}: {UPDATE_LABEL} is \"true\", \"patch\" or \"false\"; `{value}` leaves automatic updates off")
                }),
        );

        labels
    }

    fn health(&mut self, service: &str, value: Option<&Value>) -> Result<Option<Health>> {
        let Some(value) = value else { return Ok(None) };
        let health = Health::parse(service, value, &mut self.warnings)?;
        if health.is_none() {
            self.warnings.push(format!(
                "{service}: a healthcheck without a test only tunes the image's own check, which isn't supported; ignored"
            ));
        }

        Ok(health)
    }

    fn build(&mut self, service: &str, value: &Value, env: &BTreeMap<String, String>) -> Result<Build> {
        let build = match value {
            Value::Mapping(map) => {
                let ignored: Vec<String> = map
                    .keys()
                    .filter_map(scalar)
                    .filter(|key| !matches!(key.as_str(), "context" | "dockerfile" | "args" | "target"))
                    .collect();
                if !ignored.is_empty() {
                    self.warnings.push(format!(
                        "{service}: ignored unsupported build keys: {}",
                        ignored.join(", ")
                    ));
                }
                Build {
                    context: map.get("context").and_then(scalar).unwrap_or_else(|| ".".to_owned()),
                    dockerfile: map.get("dockerfile").and_then(scalar),
                    args: environment(map.get("args"), env),
                    target: map.get("target").and_then(scalar),
                }
            }
            other => Build {
                context: scalar(other).unwrap_or_default(),
                dockerfile: None,
                args: Vec::new(),
                target: None,
            },
        };

        if !is_relative_path(&build.context) {
            return Err(invalid(
                "build context",
                &format!("{service}: `{}` must be a folder in the repository", build.context),
            ));
        }
        if let Some(dockerfile) = &build.dockerfile
            && !is_relative_path(dockerfile)
        {
            return Err(invalid(
                "dockerfile",
                &format!("{service}: `{dockerfile}` must be a file in the repository"),
            ));
        }
        if let Some(target) = &build.target
            && !is_valid_name(target)
        {
            return Err(invalid("build target", target));
        }
        if let Some((key, _)) = build
            .args
            .iter()
            .find(|(key, _)| key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        {
            return Err(invalid("build arg", key));
        }

        Ok(build)
    }

    /// Makes every service run exactly the image with the ID that `images` has under its name,
    /// for a rollback. Set `runtime` first: the engines spell an ID differently.
    pub fn pin_images(&mut self, images: &BTreeMap<String, String>) -> Result<()> {
        if let Some(missing) = self.services.iter().find(|s| !images.contains_key(&s.name)) {
            return Err(invalid("image ID", &format!("{} has none on record", missing.name)));
        }

        self.pin_some(images)
    }

    /// `pin_images` for the services in `images` alone. The others keep the image they name.
    pub fn pin_some(&mut self, images: &BTreeMap<String, String>) -> Result<()> {
        for service in &mut self.services {
            let Some(id) = images.get(&service.name) else { continue };
            if !is_image_id(id) {
                return Err(invalid("image ID", &format!("{} has none on record", service.name)));
            }
            service.pinned = Some(self.runtime.image_reference(id));
            service.build = None;
        }

        Ok(())
    }

    /// What a service's container is made from, apart from its image, in a form two deploys can
    /// be compared by. Without the labels only the hub reads, which change nothing in it. A
    /// database is called and calls nobody by the hub's names, so those don't count for one.
    pub fn settings_of(&self, service: &str) -> Option<serde_json::Value> {
        const ONLY_READ: [&str; 3] = [NAME_LABEL, ICON_LABEL, UPDATE_LABEL];
        let service = self.services.iter().find(|s| s.name == service)?;
        let labels: BTreeMap<&str, &str> = service
            .labels
            .iter()
            .filter(|(key, _)| !ONLY_READ.contains(&key.as_str()))
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        let env: BTreeMap<&str, &str> = service.env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let sorted = |items: &[String]| items.iter().cloned().collect::<BTreeSet<_>>();
        let hosts: BTreeSet<&(String, String)> = match Engine::detect(&service.image) {
            Some(_) => BTreeSet::new(),
            None => self.extra_hosts.iter().collect(),
        };

        Some(serde_json::json!({
            "command": service.command,
            "entrypoint": service.entrypoint,
            "env": env,
            "extra_hosts": hosts,
            "health": service.health,
            "labels": labels,
            "mounts": sorted(&service.mounts),
            "networks": sorted(&self.shared_networks),
            "ports": sorted(&service.ports),
            "restart": self.runtime.restart_policy(&service.restart),
            "user": service.user,
            "working_dir": service.working_dir,
        }))
    }

    /// How a container of `service` that was made from the settings `placed` compares with one that
    /// would be made now. Every name of the hub stands in every container, so one that is new to it
    /// counts only when its settings mention it. One that is gone misleads nobody.
    pub(crate) fn likeness(&self, service: &str, placed: &serde_json::Value) -> Likeness {
        let Some(now) = self.settings_of(service) else {
            return Likeness::Other;
        };
        let (known, placed) = without_hosts(placed.clone());
        let (hosts, now) = without_hosts(now);
        if now != placed {
            return Likeness::Other;
        }

        let settings = now.to_string().to_lowercase();
        let (mut newer, mut moved) = (BTreeSet::new(), BTreeSet::new());
        for (name, addresses) in hosts {
            match known.get(&name) {
                Some(known) if *known == addresses => {}
                None if !settings.contains(&name.to_lowercase()) => {
                    newer.insert(name);
                }
                _ => {
                    moved.insert(name);
                }
            }
        }

        match moved.is_empty() {
            true => Likeness::Same { newer },
            false => Likeness::Misled { names: moved },
        }
    }

    /// The names of the images the services run, as `Containers::image_ids` takes them.
    pub fn image_references(&self) -> Vec<String> {
        let references: BTreeSet<&str> = self.services.iter().map(StackService::image_to_run).collect();

        references.into_iter().map(str::to_owned).collect()
    }

    /// Whether deploying needs the repository on the target machine.
    pub fn builds(&self) -> bool {
        self.services.iter().any(|s| s.build.is_some())
    }

    /// The volume a deploy copies the repository into before building, and removes after.
    pub fn source_volume(&self) -> String {
        format!("{}-source", self.name)
    }

    /// Turns every build's paths into absolute ones under `root`, the repository's copy on the
    /// target machine. `compose_dir` is the Compose file's folder in the repository, which
    /// Compose resolves contexts against. Nothing may point outside the repository.
    pub fn locate_builds(&mut self, root: &str, compose_dir: &str) -> Result<()> {
        let root = root.trim_end_matches('/');
        for service in &mut self.services {
            let Some(build) = &mut service.build else { continue };
            let outside = || {
                invalid(
                    "build context",
                    &format!("{}: points outside the repository", service.name),
                )
            };

            let context = inside(&format!("{compose_dir}/{}", build.context)).ok_or_else(outside)?;
            if let Some(dockerfile) = &build.dockerfile {
                let file = inside(&format!("{context}/{dockerfile}")).ok_or_else(outside)?;
                build.dockerfile = Some(format!("{root}/{file}"));
            }
            build.context = format!("{root}/{context}");
        }

        Ok(())
    }

    fn mount(
        &self,
        service: &str,
        value: &Value,
        declared: &BTreeMap<String, Option<String>>,
    ) -> Result<(String, Option<Volume>)> {
        let (source, target, options) = match value {
            Value::Mapping(map) => {
                let field = |key: &str| map.get(key).and_then(scalar);
                let read_only = map.get("read_only").and_then(Value::as_bool).unwrap_or(false);
                (
                    field("source").unwrap_or_default(),
                    field("target").unwrap_or_default(),
                    read_only.then(|| "ro".to_owned()),
                )
            }
            other => {
                let spec = scalar(other).unwrap_or_default();
                let mut parts = spec.splitn(3, ':');
                match (parts.next(), parts.next(), parts.next()) {
                    (Some(target), None, _) => (String::new(), target.to_owned(), None),
                    (Some(source), Some(target), options) => {
                        (source.to_owned(), target.to_owned(), options.map(str::to_owned))
                    }
                    _ => (String::new(), String::new(), None),
                }
            }
        };

        if !target.starts_with('/') {
            return Err(invalid(
                "volume",
                &format!("{service}: `{target}` is not an absolute container path"),
            ));
        }
        if let Some(options) = &options
            && !options.chars().all(|c| c.is_ascii_alphanumeric() || c == ',')
        {
            return Err(invalid("volume options", options));
        }

        let with_options = |source: &str| match &options {
            Some(options) => format!("{source}:{target}:{options}"),
            None => format!("{source}:{target}"),
        };

        if source.is_empty() {
            return Ok((target.clone(), None));
        }

        if source.starts_with('.') || source.starts_with('~') {
            return Err(invalid(
                "volume",
                &format!("{service}: relative bind mount `{source}`; use a named volume or an absolute path"),
            ));
        }

        let (kind, podman_source) = if source.starts_with('/') {
            (VolumeKind::Bind, source.clone())
        } else {
            if !is_valid_name(&source) {
                return Err(invalid("volume name", &source));
            }
            match declared.get(&source) {
                Some(Some(external)) => (VolumeKind::External, external.clone()),
                _ => (VolumeKind::Named, format!("{}_{source}", self.name)),
            }
        };

        let volume = Volume {
            service: service.to_owned(),
            kind,
            source: podman_source.clone(),
            target: target.clone(),
        };

        Ok((with_options(&podman_source), Some(volume)))
    }

    /// The builds of a Docker server, with every path resolved inside the repository.
    /// `compose_dir` is the Compose file's folder there.
    pub fn streamed_builds(&self, compose_dir: &str) -> Result<Vec<StreamedBuild>> {
        let mut builds = Vec::new();
        for service in &self.services {
            let Some(build) = &service.build else { continue };
            let refuse = |what: &str| invalid("build", &format!("{}: {what}", service.name));

            let context = inside(&format!("{compose_dir}/{}", build.context))
                .ok_or_else(|| refuse("the context points outside the repository"))?;
            let mut args = args(["build", "--pull", "--tag"]);
            args.push(service.image.clone());
            args.extend(["--label".into(), format!("{STACK_LABEL}={}", self.name)]);
            if let Some(dockerfile) = &build.dockerfile {
                let file = inside(dockerfile)
                    .ok_or_else(|| refuse("on a Docker server the dockerfile has to be inside its build context"))?;
                args.extend(["--file".into(), file]);
            }
            for (key, value) in &build.args {
                args.extend(["--build-arg".into(), format!("{key}={value}")]);
            }
            if let Some(target) = &build.target {
                args.extend(["--target".into(), target.clone()]);
            }
            args.push("-".into());

            builds.push(StreamedBuild {
                service: service.name.clone(),
                context,
                args,
            });
        }

        Ok(builds)
    }

    /// What a deploy does before it makes a container: networks, volumes and images. Nothing that
    /// runs is touched.
    pub fn prepare_steps(&self) -> Vec<Step> {
        let label = format!("{STACK_LABEL}={}", self.name);
        let mut steps = vec![self.runtime.create_network(&self.name, Some(&label))];
        for network in &self.shared_networks {
            steps.push(self.runtime.create_network(network, None));
        }

        let owned: BTreeSet<&str> = self
            .volumes
            .iter()
            .filter(|v| v.kind == VolumeKind::Named)
            .map(|v| v.source.as_str())
            .collect();
        for volume in owned {
            steps.push(self.runtime.create_volume(volume, &label));
        }

        let built: BTreeSet<&str> = self
            .services
            .iter()
            .filter(|s| s.build.is_some())
            .map(|s| s.image.as_str())
            .collect();
        let images: BTreeSet<&str> = self
            .services
            .iter()
            .filter(|s| s.pinned.is_none())
            .map(|s| s.image.as_str())
            .filter(|image| !built.contains(image))
            .collect();
        for image in images {
            let mut pull = Step::new(format!("Pull {image}"), vec!["pull".into(), image.to_owned()]);
            pull.timeout = PULL_TIMEOUT;
            steps.push(pull);
        }

        // A Docker server has built its images already, from contexts streamed to it.
        let builds_here = self.builds() && self.runtime.builds_on_its_machine();
        for service in &self.services {
            if let Some(build) = &service.build
                && builds_here
            {
                let mut step = Step::new(format!("Build {}", service.name), self.build_args(service, build));
                step.timeout = BUILD_TIMEOUT;
                steps.push(step);
            }
        }
        if builds_here {
            steps.push(
                Step::new(
                    "Remove the repository copy",
                    args(["volume", "rm", "--force", &self.source_volume()]),
                )
                .tolerant(),
            );
        }

        steps
    }

    /// A wait for `container`, which runs `service` and has this `check`.
    pub(crate) fn wait_for(&self, service: &str, container: String, until: Until, check: Option<Check>) -> Wait {
        let limit = match (until, check) {
            (Until::Healthy, Some(check)) => check.timing.limit(),
            _ => WAIT_CAP,
        };

        Wait {
            service: service.to_owned(),
            container,
            until,
            limit,
            check,
            is_needed: self
                .services
                .iter()
                .flat_map(|other| &other.depends_on)
                .any(|dependency| dependency.service == service && dependency.condition == Condition::ServiceHealthy),
            may_end: false,
            patience: Some(PATIENCE),
        }
    }

    fn build_args(&self, service: &StackService, build: &Build) -> Vec<String> {
        let mut command = args(["build", "--pull=newer"]);
        command.extend(self.runtime.image_format().iter().map(|&word| word.to_owned()));
        command.extend(["--tag".into(), service.image.clone()]);
        command.extend(["--label".into(), format!("{STACK_LABEL}={}", self.name)]);
        if let Some(dockerfile) = &build.dockerfile {
            command.extend(["--file".into(), dockerfile.clone()]);
        }
        for (key, value) in &build.args {
            command.extend(["--build-arg".into(), format!("{key}={value}")]);
        }
        if let Some(target) = &build.target {
            command.extend(["--target".into(), target.clone()]);
        }
        command.push(build.context.clone());
        command
    }

    /// The arguments of the command `verb` that makes a container for `service`.
    pub(crate) fn container_args(&self, verb: &[&str], service: &StackService, role: Role<'_>) -> Vec<String> {
        let mut run: Vec<String> = verb.iter().map(|&word| word.to_owned()).collect();
        run.extend(["--name".into(), role.name.to_owned()]);
        let networks: Vec<&str> = std::iter::once(self.name.as_str())
            .chain(self.shared_networks.iter().map(String::as_str))
            .collect();
        run.extend(self.runtime.networks(&networks, role.alias));
        for (name, address) in &self.extra_hosts {
            run.extend(["--add-host".into(), format!("{name}:{address}")]);
        }
        run.extend(["--restart".into(), role.restart.to_owned()]);
        run.extend(["--label".into(), format!("{STACK_LABEL}={}", self.name)]);
        run.extend(["--label".into(), format!("{SERVICE_LABEL}={}", service.name)]);
        for (key, value) in &service.labels {
            run.extend(["--label".into(), format!("{key}={value}")]);
        }
        for port in &service.ports {
            run.extend(["--publish".into(), port.clone()]);
        }
        for mount in &service.mounts {
            run.extend(["--volume".into(), mount.clone()]);
        }
        if let Some(dir) = &service.working_dir {
            run.extend(["--workdir".into(), dir.clone()]);
        }
        if let Some(user) = &service.user {
            run.extend(["--user".into(), user.clone()]);
        }
        if let Some(health) = &service.health {
            run.extend(health.run_args(self.runtime));
        }
        let mut command_prefix = Vec::new();
        if let Some(entrypoint) = &service.entrypoint {
            let (flag, rest) = self.runtime.entrypoint(entrypoint);
            run.extend(flag);
            command_prefix = rest;
        }
        if service.pinned.is_some() {
            run.extend(args(["--pull", "never"]));
        }
        run.push(service.image_to_run().to_owned());
        run.extend(command_prefix);
        run.extend(service.command.iter().cloned());
        run
    }
}

/// What sets a container apart from another one of the same service.
pub(crate) struct Role<'a> {
    pub name: &'a str,
    /// What the stack's other containers reach it by.
    pub alias: &'a str,
    pub restart: &'a str,
}

/// Stops every container of a stack and keeps it stopped through a reboot. Podman older than
/// 5.1 has no `update --restart`, so there a stopped service comes back after a reboot.
pub fn stop_steps(containers: &[String]) -> Vec<Step> {
    containers
        .iter()
        .flat_map(|name| {
            [
                Step::new(format!("Stop {name}"), vec!["stop".into(), name.clone()]),
                Step::new(
                    format!("Keep {name} stopped after a reboot"),
                    args(["update", "--restart", "no", name]),
                )
                .tolerant(),
            ]
        })
        .collect()
}

/// Removes a stack's containers and network. Its volumes go only when `volumes` names them.
pub fn remove_steps(stack: &str, containers: &[String], volumes: &[String]) -> Vec<Step> {
    let mut steps: Vec<Step> = containers
        .iter()
        .map(|name| {
            Step::new(
                format!("Remove {name}"),
                vec!["rm".into(), "--force".into(), name.clone()],
            )
        })
        .collect();
    steps.push(Step::new(format!("Network {stack}"), args(["network", "rm", stack])).tolerant());
    for volume in volumes {
        steps.push(Step::new(format!("Volume {volume}"), args(["volume", "rm", volume])).tolerant());
    }
    steps
}

/// An image's full ID as `Container::image_id` has it.
pub fn is_image_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// A path as a Compose file may write it for a build: relative, plain characters. `..` is
/// allowed here; `inside` resolves it once the Compose file's folder is known.
fn is_relative_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 300
        && !path.starts_with(['/', '~', '-'])
        && !path.contains("://")
        && path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/'))
}

/// Resolves `..` and refuses any path that climbs above the repository root.
fn inside(path: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }

    Some(if parts.is_empty() {
        ".".to_owned()
    } else {
        parts.join("/")
    })
}

fn invalid(what: &'static str, value: &str) -> OpsError {
    OpsError::Invalid {
        what,
        value: value.to_owned(),
    }
}

pub(crate) fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn list(value: Option<&Value>) -> Vec<&Value> {
    value
        .and_then(Value::as_sequence)
        .map(|s| s.iter().collect())
        .unwrap_or_default()
}

/// Compose accepts both `KEY: value` mappings and `KEY=value` lists.
pub(crate) fn pairs(value: Option<&Value>) -> Vec<(String, String)> {
    match value {
        Some(Value::Mapping(map)) => map
            .iter()
            .filter_map(|(k, v)| Some((scalar(k)?, scalar(v).unwrap_or_default())))
            .collect(),
        Some(Value::Sequence(items)) => items
            .iter()
            .filter_map(scalar)
            .map(|item| match item.split_once('=') {
                Some((k, v)) => (k.to_owned(), v.to_owned()),
                None => (item, String::new()),
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn environment(value: Option<&Value>, env: &BTreeMap<String, String>) -> Vec<(String, String)> {
    let bare_keys: BTreeSet<String> = match value {
        Some(Value::Sequence(items)) => items.iter().filter_map(scalar).filter(|i| !i.contains('=')).collect(),
        Some(Value::Mapping(map)) => map
            .iter()
            .filter(|(_, v)| v.is_null())
            .filter_map(|(k, _)| scalar(k))
            .collect(),
        _ => BTreeSet::new(),
    };

    pairs(value)
        .into_iter()
        .filter_map(|(key, value)| {
            if bare_keys.contains(&key) {
                env.get(&key).map(|v| (key, v.clone()))
            } else {
                Some((key, value))
            }
        })
        .collect()
}

fn command(value: Option<&Value>) -> Result<Vec<String>> {
    match value {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Sequence(items)) => Ok(items.iter().filter_map(scalar).collect()),
        Some(other) => {
            let line = scalar(other).unwrap_or_default();
            shlex::split(&line).ok_or_else(|| invalid("command", &line))
        }
    }
}

fn depends_on(service: &str, value: Option<&Value>) -> Result<Vec<Dependency>> {
    let Some(Value::Mapping(map)) = value else {
        return Ok(list(value)
            .into_iter()
            .filter_map(scalar)
            .map(|name| Dependency {
                service: name,
                condition: Condition::ServiceStarted,
            })
            .collect());
    };

    map.iter()
        .filter_map(|(name, body)| Some((scalar(name)?, body)))
        .map(|(name, body)| {
            if !matches!(body, Value::Mapping(_) | Value::Null) {
                return Err(invalid(
                    "depends_on",
                    &format!("{service}: {name} must be a mapping such as `{name}: {{condition: service_healthy}}`"),
                ));
            }
            let condition = match body.get("condition").and_then(scalar).as_deref() {
                None | Some("service_started") => Condition::ServiceStarted,
                Some("service_healthy") => Condition::ServiceHealthy,
                Some("service_completed_successfully") => Condition::ServiceCompletedSuccessfully,
                Some(other) => {
                    return Err(invalid(
                        "depends_on",
                        &format!("{service}: unknown condition `{other}` for {name}"),
                    ));
                }
            };
            Ok(Dependency {
                service: name,
                condition,
            })
        })
        .collect()
}

/// One that isn't a port is named by its place: a password that got there by mistake would go into the
/// log of a deploy, and from there to whoever is told of its end.
fn ports(service: &str, value: Option<&Value>) -> Result<Vec<String>> {
    list(value)
        .into_iter()
        .enumerate()
        .map(|(at, entry)| {
            port(entry).ok_or_else(|| {
                invalid(
                    "port",
                    &format!(
                        "{service}: entry {} under `ports` is not a port such as 8080:80: check it and its variables",
                        at + 1
                    ),
                )
            })
        })
        .collect()
}

/// An entry of `ports:` as the engine takes it. `None` for anything else, which neither gets there nor
/// is shown.
pub(crate) fn port(value: &Value) -> Option<String> {
    let mut value = value.clone();
    value.apply_merge().ok()?;
    let spec = match &value {
        Value::Mapping(map) => {
            let field = |key: &str| map.get(key).and_then(scalar);
            let target = field("target").unwrap_or_default();
            let mut spec = match (field("host_ip"), field("published")) {
                (Some(ip), Some(published)) => format!("{ip}:{published}:{target}"),
                (None, Some(published)) => format!("{published}:{target}"),
                _ => target,
            };
            if let Some(protocol) = field("protocol") {
                spec = format!("{spec}/{protocol}");
            }
            spec
        }
        other => {
            let spec = scalar(other).unwrap_or_default();
            pair_of(&spec).unwrap_or(spec)
        }
    };

    is_port(&spec).then_some(spec)
}

/// Whether `spec` reads `address:host:container/protocol`, where all but the container's port may be
/// left out.
fn is_port(spec: &str) -> bool {
    let (ports, protocol) = spec.split_once('/').unwrap_or((spec, "tcp"));
    let mut parts = ports.rsplitn(3, ':');
    let (container, host, address) = (parts.next().unwrap_or_default(), parts.next(), parts.next());
    let is_number = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit()) && text.parse::<u16>().is_ok();
    let is_range = |text: &str| {
        text.split_once('-')
            .map_or_else(|| is_number(text), |(first, last)| is_number(first) && is_number(last))
    };

    is_range(container)
        // Behind an address it may be empty: the engine picks one.
        && host.is_none_or(|host| is_range(host) || host.is_empty() && address.is_some())
        && address.is_none_or(|address| address.trim_matches(['[', ']']).parse::<IpAddr>().is_ok())
        && ["tcp", "udp", "sctp"].iter().any(|known| protocol.eq_ignore_ascii_case(known))
}

/// `8080` → `8080:8080`, with a range or a protocol kept: one port means the same one on the
/// machine. The long form without `published` is left to the engine, which picks a free one.
pub(crate) fn pair_of(spec: &str) -> Option<String> {
    let (port, protocol) = spec.split_at(spec.find('/').unwrap_or(spec.len()));
    let is_port = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());

    port.split_once('-')
        .map_or_else(|| is_port(port), |(first, last)| is_port(first) && is_port(last))
        .then(|| format!("{port}:{port}{protocol}"))
}

/// `8080:80` → `<address>:8080:80`, `80` → `<address>::80`; a mapping that already names an
/// address is left as written.
fn bound_port(spec: &str, address: Ipv4Addr) -> String {
    let mapping = spec.split('/').next().unwrap_or_default();
    if mapping.starts_with('[') {
        return spec.to_owned();
    }
    match mapping.matches(':').count() {
        0 => format!("{address}::{spec}"),
        1 => format!("{address}:{spec}"),
        _ => spec.to_owned(),
    }
}

/// Top-level `volumes:`. External ones map to the Podman name they already have.
pub(crate) fn declared_volumes(value: Option<&Value>) -> BTreeMap<String, Option<String>> {
    let Some(Value::Mapping(map)) = value else {
        return BTreeMap::new();
    };

    map.iter()
        .filter_map(|(key, body)| {
            let key = scalar(key)?;
            let external = body.get("external").and_then(Value::as_bool).unwrap_or(false);
            let name = body.get("name").and_then(scalar).unwrap_or_else(|| key.clone());
            Some((key, external.then_some(name)))
        })
        .collect()
}

/// Orders services so each starts after the ones it depends on.
fn in_start_order(services: Vec<StackService>) -> Result<Vec<StackService>> {
    let names: BTreeSet<String> = services.iter().map(|s| s.name.clone()).collect();
    for service in &services {
        if let Some(missing) = service.depends_on.iter().find(|d| !names.contains(&d.service)) {
            return Err(invalid(
                "depends_on",
                &format!("{} depends on unknown service {}", service.name, missing.service),
            ));
        }
    }

    let mut pending = services;
    let mut started: BTreeSet<String> = BTreeSet::new();
    let mut ordered = Vec::with_capacity(pending.len());

    while !pending.is_empty() {
        let (ready, waiting): (Vec<_>, Vec<_>) = pending
            .into_iter()
            .partition(|s| s.depends_on.iter().all(|d| started.contains(&d.service)));
        if ready.is_empty() {
            let names: Vec<_> = waiting.iter().map(|s| s.name.as_str()).collect();
            return Err(invalid("depends_on", &format!("cycle between {}", names.join(", "))));
        }
        started.extend(ready.iter().map(|s| s.name.clone()));
        ordered.extend(ready);
        pending = waiting;
    }

    Ok(ordered)
}

fn interpolate_tree(value: &mut Value, env: &BTreeMap<String, String>, warnings: &mut Vec<String>) -> Result<()> {
    match value {
        Value::String(s) => *s = interpolate(s, env, warnings)?,
        Value::Sequence(items) => {
            for item in items {
                interpolate_tree(item, env, warnings)?;
            }
        }
        Value::Mapping(map) => {
            for (_, item) in map.iter_mut() {
                interpolate_tree(item, env, warnings)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// The images a Compose file names. Unlike `Stack::parse` this answers for a file whose variables
/// aren't all known: what keeps one from being deployed doesn't change what it is.
pub fn images(yaml: &str, env: &BTreeMap<String, String>) -> Vec<String> {
    let Ok(root) = serde_norway::from_str::<Value>(yaml) else {
        return Vec::new();
    };

    root.get("services")
        .and_then(Value::as_mapping)
        .into_iter()
        .flatten()
        .filter_map(|(_, service)| service.get("image").and_then(scalar))
        .map(|image| interpolate(&image, env, &mut Vec::new()).unwrap_or(image))
        .collect()
}

/// The image each Compose service names, in the file's order and as it is written there, variables
/// and all. For recognising what a service runs, not for running it.
pub fn images_by_service(yaml: &str) -> Vec<(String, String)> {
    let Ok(root) = serde_norway::from_str::<Value>(yaml) else {
        return Vec::new();
    };

    root.get("services")
        .and_then(Value::as_mapping)
        .into_iter()
        .flatten()
        .filter_map(|(name, service)| Some((scalar(name)?, service.get("image").and_then(scalar)?)))
        .collect()
}

/// Compose's `$VAR`, `${VAR}`, `${VAR:-default}`, `${VAR-default}`, `${VAR:?error}` and `$$`.
pub fn interpolate(text: &str, env: &BTreeMap<String, String>, warnings: &mut Vec<String>) -> Result<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;

    while let Some(at) = rest.find('$') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];

        if let Some(after) = rest.strip_prefix('$') {
            out.push('$');
            rest = after;
        } else if let Some(braced) = rest.strip_prefix('{') {
            let end = braced
                .find('}')
                .ok_or_else(|| invalid("variable", &format!("unclosed ${{ in `{text}`")))?;
            out.push_str(&resolve(&braced[..end], env, warnings)?);
            rest = &braced[end + 1..];
        } else {
            let end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(rest.len());
            if end == 0 {
                out.push('$');
            } else {
                out.push_str(&resolve(&rest[..end], env, warnings)?);
            }
            rest = &rest[end..];
        }
    }

    out.push_str(rest);
    Ok(out)
}

fn resolve(expr: &str, env: &BTreeMap<String, String>, warnings: &mut Vec<String>) -> Result<String> {
    let split = expr.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
    let (name, op) = match split {
        Some(at) => expr.split_at(at),
        None => (expr, ""),
    };
    let value = env.get(name);

    let (set_or_empty, arg) = if let Some(arg) = op.strip_prefix(":-") {
        (value.filter(|v| !v.is_empty()), Some(("default", arg)))
    } else if let Some(arg) = op.strip_prefix('-') {
        (value, Some(("default", arg)))
    } else if let Some(arg) = op.strip_prefix(":?") {
        (value.filter(|v| !v.is_empty()), Some(("error", arg)))
    } else if let Some(arg) = op.strip_prefix('?') {
        (value, Some(("error", arg)))
    } else if op.is_empty() {
        (value, None)
    } else {
        return Err(invalid("variable", expr));
    };

    match (set_or_empty, arg) {
        (Some(value), _) => Ok(value.clone()),
        (None, Some(("default", default))) => Ok(default.to_owned()),
        (None, Some((_, message))) => Err(invalid("variable", &format!("{name}: {message}"))),
        (None, None) => {
            warnings.push(format!("{name} is not set; using an empty string"));
            Ok(String::new())
        }
    }
}

/// Settings apart from the hub's names in them, and where each of those leads.
fn without_hosts(mut settings: serde_json::Value) -> (BTreeMap<String, BTreeSet<String>>, serde_json::Value) {
    let hosts = settings
        .as_object_mut()
        .and_then(|settings| settings.remove("extra_hosts"));
    let hosts: Vec<(String, String)> = hosts
        .and_then(|hosts| serde_json::from_value(hosts).ok())
        .unwrap_or_default();
    let mut leads: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (name, address) in hosts {
        leads.entry(name).or_default().insert(address);
    }

    (leads, settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    const APP: &str = r#"
services:
  web:
    image: docker.io/library/nginx:${NGINX_TAG:-1.27}
    ports: ["8080:80", {target: 443, published: 8443, protocol: tcp}]
    environment:
      DB_PASSWORD: ${DB_PASSWORD}
      PLAIN: "yes"
    volumes:
      - site:/usr/share/nginx/html:ro
      - /srv/certs:/certs
    depends_on: [db]
    healthcheck:
      test: ["CMD", "true"]
    cap_add: [NET_ADMIN]
  db:
    image: docker.io/library/mariadb:11
    command: --max-connections=50 "--character-set-server=utf8mb4"
    environment:
      - MARIADB_ROOT_PASSWORD=$DB_PASSWORD
      - SECRET
    volumes:
      - type: volume
        source: data
        target: /var/lib/mysql
      - shared:/shared
volumes:
  site:
  data:
  shared:
    external: true
    name: common-files
"#;

    fn env() -> BTreeMap<String, String> {
        BTreeMap::from([
            ("DB_PASSWORD".to_owned(), "hunter2".to_owned()),
            ("SECRET".to_owned(), "s3cr3t".to_owned()),
        ])
    }

    fn stack() -> Stack {
        Stack::parse("blog-x1y2z3", APP, &env()).unwrap()
    }

    /// The steps of a first deploy.
    fn every_step(stack: &Stack) -> Vec<Step> {
        crate::rollout::tests::steps_of(stack, &[])
    }

    #[test]
    fn a_port_may_come_through_a_merge_in_its_entry() {
        let ports = |entry: &str| {
            let file = format!(
                "x-bind: &bind {{published: 8080, protocol: udp}}\nservices:\n  web: {{image: x, ports: [{entry}]}}\n"
            );
            Stack::parse("s", &file, &BTreeMap::new()).map(|stack| stack.services[0].ports.clone())
        };

        assert_eq!(ports("{<<: *bind, target: 80}").unwrap(), ["8080:80/udp"]);
        assert_eq!(
            ports("{<<: *bind, target: 80, published: 81}").unwrap(),
            ["81:80/udp"],
            "what stands there goes first"
        );
        assert!(ports("{<<: 8080, target: 80}").is_err());
    }

    #[test]
    fn a_volume_is_known_by_the_name_the_file_gives_it() {
        let stack = stack();

        assert_eq!(stack.logical_name("blog-x1y2z3_site"), Some("site"));
        assert_eq!(stack.logical_name("blog-x1y2z3_from_before"), Some("from_before"));
        for other in ["blog-x1y2z3", "blog-x1y2z3_", "blog-x1y2z34_site", "common-files"] {
            assert_eq!(stack.logical_name(other), None, "{other}");
        }
    }

    #[test]
    fn a_pinned_stack_runs_the_images_it_is_given_and_fetches_nothing() {
        let compose = "services:\n  web:\n    build: .\n  db:\n    image: mariadb:11\n";
        let mut stack = Stack::parse("blog", compose, &BTreeMap::new()).unwrap();
        stack.runtime = Runtime::Docker;
        let (web, db) = ("a".repeat(64), "b".repeat(64));

        let only_web = BTreeMap::from([("web".to_owned(), web.clone())]);
        assert!(stack.clone().pin_images(&only_web).is_err());
        let a_name = BTreeMap::from([
            ("web".to_owned(), web.clone()),
            ("db".to_owned(), "mariadb:11".to_owned()),
        ]);
        assert!(stack.clone().pin_images(&a_name).is_err());

        let images = BTreeMap::from([("web".to_owned(), web.clone()), ("db".to_owned(), db)]);
        stack.pin_images(&images).unwrap();
        let steps = every_step(&stack);

        assert!(!stack.builds());
        assert!(
            steps
                .iter()
                .all(|step| !matches!(step.args[0].as_str(), "pull" | "build"))
        );
        let web_step = steps.iter().find(|step| step.title == "Create web").unwrap();
        let end = ["--pull".to_owned(), "never".to_owned(), format!("sha256:{web}")];
        assert!(web_step.args.ends_with(&end), "{:?}", web_step.args);
    }

    #[test]
    fn only_the_named_services_are_pinned() {
        let compose = "services:\n  web:\n    build: .\n  db:\n    image: mariadb:11\n";
        let mut stack = Stack::parse("blog", compose, &BTreeMap::new()).unwrap();
        let web = "a".repeat(64);
        stack
            .pin_some(&BTreeMap::from([("web".to_owned(), web.clone())]))
            .unwrap();

        assert!(!stack.builds());
        assert_eq!(stack.image_references(), [web, "mariadb:11".to_owned()]);
        let titles: Vec<String> = stack.prepare_steps().into_iter().map(|step| step.title).collect();
        assert_eq!(titles, ["Network blog", "Pull mariadb:11"]);
    }

    #[test]
    fn a_name_counts_when_it_moved_or_is_mentioned() {
        let of = |image: &str, hosts: &[(&str, &str)]| {
            let yaml =
                format!("services: {{web: {{image: {image}, environment: {{SHOP: 'https://Shop.internal/'}}}}}}");
            let mut stack = Stack::parse("s", &yaml, &BTreeMap::new()).unwrap();
            stack.extra_hosts = hosts.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())).collect();
            stack
        };
        let names = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect::<BTreeSet<_>>();
        let made = of("x", &[("a.internal", "10.0.0.1")]).settings_of("web").unwrap();
        let now = |hosts: &[(&str, &str)]| of("x", hosts).likeness("web", &made);

        let same = |newer: &[&str]| Likeness::Same { newer: names(newer) };
        let misled = |moved: &[&str]| Likeness::Misled { names: names(moved) };
        assert_eq!(now(&[("a.internal", "10.0.0.1")]), same(&[]));
        assert_eq!(now(&[]), same(&[]), "a name that is gone");
        assert_eq!(
            now(&[("a.internal", "10.0.0.1"), ("b.internal", "10.0.0.1")]),
            same(&["b.internal"])
        );
        assert_eq!(now(&[("a.internal", "10.0.0.2")]), misled(&["a.internal"]));
        assert_eq!(
            now(&[("b.internal", "10.0.0.1"), ("shop.internal", "10.0.0.1")]),
            misled(&["shop.internal"])
        );
        assert_eq!(
            of("postgres:17", &[("a.internal", "10.0.0.2")]).likeness("web", &made),
            same(&[])
        );
        assert_eq!(stack().likeness("web", &made), Likeness::Other);
    }

    #[test]
    fn settings_tell_what_a_container_is_made_from() {
        let of = |yaml: &str, hosts: &[(&str, &str)]| {
            let mut stack = Stack::parse("s", yaml, &BTreeMap::new()).unwrap();
            stack.extra_hosts = hosts.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())).collect();
            stack.settings_of("web").unwrap()
        };
        let web = "services: {web: {image: x, ports: ['80:80'], environment: {A: 1, B: 2}}}";
        let same = [
            "services: {web: {image: 'x:2', ports: ['80:80'], environment: [B=2, A=1]}}",
            "services: {web: {image: x, ports: ['80:80'], environment: {A: 1, B: 2}, labels: {rizzy.name: Shop, rizzy.icon: cart, rizzy.update: 'true'}}}",
        ];
        for yaml in same {
            assert_eq!(of(yaml, &[]), of(web, &[]), "{yaml}");
        }
        let other = [
            "services: {web: {image: x, ports: ['81:80'], environment: {A: 1, B: 2}}}",
            "services: {web: {image: x, ports: ['80:80'], environment: {A: 1, B: 3}}}",
            "services: {web: {image: x, ports: ['80:80'], environment: {A: 1, B: 2}, labels: {rizzy.url: 'http://a'}}}",
            "services: {web: {image: x, ports: ['80:80'], environment: {A: 1, B: 2}, command: x}}",
        ];
        for yaml in other {
            assert_ne!(of(yaml, &[]), of(web, &[]), "{yaml}");
        }
        let hosts = [("a.internal", "10.0.0.1")];
        assert_ne!(of(web, &hosts), of(web, &[]));
        let database = "services: {web: {image: 'postgres:17'}}";
        assert_eq!(of(database, &hosts), of(database, &[]), "a database calls nobody");
    }

    #[test]
    fn ports_without_an_address_are_bound_to_the_one_given() {
        let address = Ipv4Addr::new(10, 213, 7, 2);

        assert_eq!(bound_port("8080:80", address), "10.213.7.2:8080:80");
        assert_eq!(bound_port("8443:443/tcp", address), "10.213.7.2:8443:443/tcp");
        assert_eq!(bound_port("80", address), "10.213.7.2::80");
        assert_eq!(
            bound_port("8000-8010:8000-8010/udp", address),
            "10.213.7.2:8000-8010:8000-8010/udp"
        );
        assert_eq!(bound_port("127.0.0.1:8080:80", address), "127.0.0.1:8080:80");
        assert_eq!(bound_port("0.0.0.0:25:25", address), "0.0.0.0:25:25");
        assert_eq!(bound_port("[::1]:8080:80", address), "[::1]:8080:80");
    }

    #[test]
    fn one_port_is_the_same_on_the_machine_and_in_the_container() {
        let yaml = r#"
services:
  app:
    image: x
    ports: [8080, "53/udp", "9000-9002", "${PORT}", "8443:443", "127.0.0.1::81", {target: 90}, {target: 91, published: 92}]
"#;
        let env = BTreeMap::from([("PORT".to_owned(), "3000".to_owned())]);
        let stack = Stack::parse("x", yaml, &env).unwrap();

        assert_eq!(
            stack.services[0].ports,
            [
                "8080:8080",
                "53:53/udp",
                "9000-9002:9000-9002",
                "3000:3000",
                "8443:443",
                "127.0.0.1::81",
                "90",
                "92:91"
            ]
        );
    }

    #[test]
    fn an_unnamed_volume_and_an_unknown_update_are_warned_about() {
        let yaml = "services: {web: {image: x, volumes: [/data, 'a:/b'], labels: {rizzy.update: weekly}}, db: {image: x, labels: {rizzy.update: 'false'}}}";
        let stack = Stack::parse("x", yaml, &BTreeMap::new()).unwrap();

        assert_eq!(
            stack.warnings,
            [
                "web keeps data in an unnamed volume at /data. It is deleted with the old container: give it a name under volumes.",
                "web: rizzy.update is \"true\", \"patch\" or \"false\"; `weekly` leaves automatic updates off",
            ]
        );
    }

    #[test]
    fn services_start_after_their_dependencies() {
        let names: Vec<_> = stack().services.iter().map(|s| s.name.clone()).collect();

        assert_eq!(names, ["db", "web"]);
    }

    #[test]
    fn variables_and_both_environment_forms_resolve() {
        let stack = stack();
        let (db, web) = (&stack.services[0], &stack.services[1]);

        assert_eq!(web.image, "docker.io/library/nginx:1.27");
        assert!(web.env.contains(&("DB_PASSWORD".into(), "hunter2".into())));
        assert!(db.env.contains(&("MARIADB_ROOT_PASSWORD".into(), "hunter2".into())));
        assert!(db.env.contains(&("SECRET".into(), "s3cr3t".into())));
        assert_eq!(db.command, ["--max-connections=50", "--character-set-server=utf8mb4"]);
    }

    #[test]
    fn volumes_are_classified_for_backups() {
        let stack = stack();
        let kinds: Vec<_> = stack.volumes.iter().map(|v| (v.source.as_str(), v.kind)).collect();

        assert!(kinds.contains(&("blog-x1y2z3_site", VolumeKind::Named)));
        assert!(kinds.contains(&("blog-x1y2z3_data", VolumeKind::Named)));
        assert!(kinds.contains(&("common-files", VolumeKind::External)));
        assert!(kinds.contains(&("/srv/certs", VolumeKind::Bind)));
        assert_eq!(stack.services[1].mounts[0], "blog-x1y2z3_site:/usr/share/nginx/html:ro");
    }

    #[test]
    fn labels_that_belong_to_the_hub_are_ignored() {
        for labels in [
            "{rizzy.stack: other, rizzy.service: x, rizzy.database: x, rizzy.helper: wiki_data, rizzy.name: Wiki}",
            "[rizzy.stack=other, rizzy.service=x, rizzy.database=x, rizzy.helper=wiki_data, rizzy.name=Wiki]",
        ] {
            let file = format!("services:\n  web:\n    image: x\n    labels: {labels}\n");
            let stack = Stack::parse("wiki", &file, &BTreeMap::new()).unwrap();

            assert_eq!(stack.services[0].labels, [("rizzy.name".to_owned(), "Wiki".to_owned())]);
            assert_eq!(stack.warnings.len(), 4);
            assert_eq!(
                stack.warnings[0],
                "web: the label rizzy.stack belongs to the hub and is ignored"
            );
        }
    }

    #[test]
    fn unsupported_keys_warn_instead_of_vanishing() {
        assert!(stack().warnings.iter().any(|w| w.contains("cap_add")));
        assert!(!stack().warnings.iter().any(|w| w.contains("healthcheck")));
    }

    #[test]
    fn deploy_creates_owned_volumes_pulls_then_runs_in_order() {
        let stack = stack();
        let steps = every_step(&stack);
        let titles: Vec<_> = steps.iter().map(|s| s.title.as_str()).collect();

        assert_eq!(
            titles,
            [
                "Network blog-x1y2z3",
                "Volume blog-x1y2z3_data",
                "Volume blog-x1y2z3_site",
                "Pull docker.io/library/mariadb:11",
                "Pull docker.io/library/nginx:1.27",
                "Create db",
                "Create web",
                "Let db start with the machine",
                "Start db",
                "Let web start with the machine",
                "Start web",
                "web: waiting to be healthy",
                "web: waiting to be healthy",
            ]
        );
        assert!(steps[11].wait.is_some() && steps[11].args.is_empty());

        let web = &steps[6].args;
        assert!(web.windows(2).any(|w| w == ["--network-alias", "web"]));
        assert!(web.windows(2).any(|w| w == ["--publish", "8443:443/tcp"]));
        assert_eq!(web[web.len() - 1], "docker.io/library/nginx:1.27");

        // Secrets go to the engine apart from the arguments, which show in process lists.
        assert!(steps[6].env.contains(&("DB_PASSWORD".into(), "hunter2".into())));
        assert!(steps.iter().flat_map(|s| &s.args).all(|arg| !arg.contains("hunter2")));
    }

    #[test]
    fn containers_also_join_shared_networks() {
        let mut stack = stack();
        stack.shared_networks = vec!["rizzy-project-1".into()];
        let steps = every_step(&stack);

        assert_eq!(steps[1].args, ["network", "create", "--ignore", "rizzy-project-1"]);
        let web = &steps.iter().find(|s| s.title == "Create web").unwrap().args;
        assert!(web.windows(2).any(|w| w == ["--network", "blog-x1y2z3"]));
        assert!(web.windows(2).any(|w| w == ["--network", "rizzy-project-1"]));
    }

    #[test]
    fn docker_gets_the_same_stack_in_its_own_words() {
        let yaml =
            "services: {web: {image: nginx, restart: unless-stopped, entrypoint: [sh, -c], command: [\"nginx\"]}}";
        let mut stack = Stack::parse("blog", yaml, &BTreeMap::new()).unwrap();
        stack.shared_networks = vec!["rizzy-project-1".into()];
        stack.runtime = Runtime::Docker;
        let steps = every_step(&stack);

        assert_eq!(
            steps[0].args,
            ["network", "create", "--label", "rizzy.stack=blog", "blog"]
        );
        assert!(steps[0].may_fail && steps[1].may_fail);
        let create = steps.iter().find(|s| s.title == "Create web").unwrap();
        let run = create.args.join(" ");
        assert!(run.starts_with("create --name next.blog-web --network name=blog,alias=web"));
        assert!(run.contains("--network name=rizzy-project-1,alias=web"));
        assert!(run.contains("--restart no"));
        let policy = steps.iter().find(|s| s.args[0] == "update").unwrap();
        assert_eq!(policy.args, ["update", "--restart", "unless-stopped", "next.blog-web"]);
        assert!(run.ends_with("--entrypoint sh nginx -c nginx"));
        assert!(!run.contains("--replace") && !run.contains("--network-alias"));
    }

    #[test]
    fn containers_resolve_the_extra_hosts() {
        let mut stack = stack();
        stack.extra_hosts = vec![("grafana-abc123.internal".into(), "10.213.7.1".into())];
        let steps = every_step(&stack);
        let web = &steps.iter().find(|s| s.title == "Create web").unwrap().args;

        assert!(
            web.windows(2)
                .any(|w| w == ["--add-host", "grafana-abc123.internal:10.213.7.1"])
        );
    }

    #[test]
    fn services_are_started_so_they_come_back_after_a_reboot() {
        let stack = Stack::parse(
            "s",
            "services: {a: {image: x}, b: {image: x, restart: 'no'}, c: {image: x, restart: on-failure}}",
            &BTreeMap::new(),
        )
        .unwrap();
        let steps = every_step(&stack);
        let policy = |name: &str| {
            let container = format!("next.s-{name}");
            let update = steps
                .iter()
                .find(|s| s.args[0] == "update" && s.args.contains(&container));
            update.map(|step| step.args[2].clone())
        };

        assert_eq!(policy("a").as_deref(), Some("always"));
        assert_eq!(policy("b"), None, "made with that policy already");
        assert_eq!(policy("c").as_deref(), Some("on-failure"));
        assert!(stack.warnings.iter().any(|w| w.starts_with("c: restart")));
    }

    #[test]
    fn stopping_keeps_containers_down_through_a_reboot() {
        let steps = stop_steps(&["s-a".to_owned()]);

        assert_eq!(steps[1].args, ["update", "--restart", "no", "s-a"]);
        assert!(steps[1].may_fail);
    }

    #[test]
    fn built_services_are_built_from_the_repository_instead_of_pulled() {
        let yaml = "
services:
  web:
    build:
      context: ../web
      dockerfile: docker/Containerfile
      args: [VERSION, MODE=prod]
      target: runtime
  worker:
    build: .
    image: ghcr.io/egor/worker:dev
  cache:
    image: redis:7
";
        let env = BTreeMap::from([("VERSION".to_owned(), "1.2".to_owned())]);
        let mut stack = Stack::parse("blog", yaml, &env).unwrap();
        assert!(stack.builds());
        stack.locate_builds("/vol/_data/", "deploy").unwrap();
        let steps = every_step(&stack);
        let titles: Vec<&str> = steps.iter().map(|s| s.title.as_str()).collect();

        assert!(titles.contains(&"Pull redis:7"));
        assert!(
            !titles
                .iter()
                .any(|t| t.contains("worker:dev") || t.contains("localhost/"))
        );
        assert_eq!(
            steps.iter().find(|s| s.title == "Build web").unwrap().args,
            [
                "build",
                "--pull=newer",
                "--format",
                "docker",
                "--tag",
                "localhost/blog-web:latest",
                "--label",
                "rizzy.stack=blog",
                "--file",
                "/vol/_data/web/docker/Containerfile",
                "--build-arg",
                "VERSION=1.2",
                "--build-arg",
                "MODE=prod",
                "--target",
                "runtime",
                "/vol/_data/web",
            ]
        );
        assert_eq!(
            steps
                .iter()
                .find(|s| s.title == "Build worker")
                .unwrap()
                .args
                .last()
                .unwrap(),
            "/vol/_data/deploy"
        );
        let removed = titles.iter().position(|t| *t == "Remove the repository copy").unwrap();
        assert!(removed < titles.iter().position(|t| *t == "Create web").unwrap());
        assert!(steps[removed].args.contains(&"blog-source".to_owned()));
    }

    #[test]
    fn a_docker_server_builds_from_a_streamed_context() {
        let yaml = "services: {web: {build: {context: ../app, dockerfile: docker/Dockerfile, target: prod}}}";
        let mut stack = Stack::parse("blog", yaml, &BTreeMap::new()).unwrap();
        stack.runtime = Runtime::Docker;

        let builds = stack.streamed_builds("deploy").unwrap();
        assert_eq!(builds[0].context, "app");
        assert_eq!(
            builds[0].args.join(" "),
            "build --pull --tag localhost/blog-web:latest --label rizzy.stack=blog --file docker/Dockerfile --target prod -"
        );
        assert!(
            every_step(&stack)
                .iter()
                .all(|step| step.args[0] != "build" && step.args[0] != "pull")
        );

        let outside = "services: {web: {build: {context: ., dockerfile: ../Dockerfile}}}";
        let stack = Stack::parse("blog", outside, &BTreeMap::new()).unwrap();
        assert!(stack.streamed_builds("deploy").is_err());
    }

    #[test]
    fn builds_never_reach_outside_the_repository() {
        let mut stack = Stack::parse("s", "services: {app: {build: ../..}}", &BTreeMap::new()).unwrap();
        assert!(stack.locate_builds("/v", "deploy").is_err());

        let mut stack = Stack::parse(
            "s",
            "services: {app: {build: {context: ., dockerfile: ../../x}}}",
            &BTreeMap::new(),
        )
        .unwrap();
        assert!(stack.locate_builds("/v", "").is_err());
    }

    #[test]
    fn a_port_that_is_none_is_named_by_its_place_and_never_quoted() {
        // The others would pass for a port by their first letter or all of them, and get to the engine.
        for secret in ["hunter2-secret", "5ecret", "9876543210", "65536"] {
            let env = BTreeMap::from([("SECRET".to_owned(), secret.to_owned())]);
            for entry in [
                "'${SECRET}:80'",
                "'8080:${SECRET}'",
                "'${SECRET}:8080:80'",
                "'8080:80/${SECRET}'",
                "{target: 80, published: '${SECRET}'}",
            ] {
                let yaml = format!("services:\n  web:\n    image: x\n    ports:\n      - 81:81\n      - {entry}\n");
                let error = Stack::parse("s", &yaml, &env).expect_err(entry);

                assert_eq!(
                    error.to_string(),
                    "invalid port: web: entry 2 under `ports` is not a port such as 8080:80: check it and its variables"
                );
                assert_eq!(
                    crate::compose_errors::explain(&error, &yaml),
                    "Line 4: web: entry 2 under `ports` is not a port such as 8080:80: check it and its variables"
                );
            }
        }
    }

    #[test]
    fn unsafe_or_unsupported_files_are_refused() {
        let refused = [
            "services: {app: {build: /srv/app}}",
            "services: {app: {build: 'https://example.com/app.git'}}",
            "services: {app: {build: {context: ., dockerfile: '-f'}}}",
            "services: {app: {build: {context: ., target: 'a b'}}}",
            "services: {app: {ports: ['80']}}",
            "services: {app: {image: '--privileged'}}",
            "services: {app: {image: x, volumes: ['./data:/data']}}",
            "services: {app: {image: x, volumes: ['data:relative']}}",
            "services: {app: {image: x, ports: ['80;rm']}}",
            "services: {app: {image: x, depends_on: [db]}}",
            "services: {a: {image: x, depends_on: [b]}, b: {image: x, depends_on: [a]}}",
            "services: {app: {image: '${MISSING:?set it}'}}",
            "services: {'-x': {image: x}}",
            "services: {}",
            "nope",
        ];

        for yaml in refused {
            assert!(Stack::parse("s", yaml, &BTreeMap::new()).is_err(), "{yaml}");
        }
    }

    const CONDITIONS: &str = r#"
services:
  web:
    image: x
    depends_on:
      db: {condition: service_healthy}
      migrate: {condition: service_completed_successfully}
      cache: {condition: service_started}
  worker:
    image: x
    depends_on:
      db: {condition: service_healthy}
  migrate:
    image: x
    restart: "no"
    depends_on: {db: {condition: service_healthy}}
  db:
    image: x
    healthcheck: {test: [CMD, pg_isready], interval: 1s, timeout: 1s, retries: 2}
  cache:
    image: x
    healthcheck: {test: redis-cli ping}
  plain:
    image: x
    healthcheck: {disable: true}
"#;

    #[test]
    fn dependents_wait_for_their_conditions_and_the_deploy_for_every_check() {
        let stack = Stack::parse("s", CONDITIONS, &BTreeMap::new()).unwrap();
        let steps = every_step(&stack);
        let titles: Vec<&str> = steps
            .iter()
            .map(|s| s.title.as_str())
            .filter(|title| title.starts_with("Start") || title.contains("waiting"))
            .collect();

        assert_eq!(
            titles,
            [
                "Start db",
                "Start cache",
                "Start plain",
                "db: waiting to be healthy",
                "Start worker",
                "db: waiting to be healthy",
                "Start migrate",
                "db: waiting to be healthy",
                "migrate: waiting to finish",
                "Start web",
                "db: waiting to be healthy",
                "cache: waiting to be healthy",
            ]
        );
        assert!(stack.warnings.is_empty(), "{:?}", stack.warnings);

        let wait = |title: &str| steps.iter().find(|s| s.title == title).unwrap().wait.clone().unwrap();
        let db = wait("db: waiting to be healthy");
        assert_eq!((db.container.as_str(), db.until), ("next.s-db", Until::Healthy));
        assert_eq!(db.limit, Duration::from_secs(2 * 3 + 30));
        assert_eq!(wait("migrate: waiting to finish").limit, WAIT_CAP);

        let run = |title: &str| steps.iter().find(|s| s.title == title).unwrap().args.join(" ");
        assert!(
            run("Create db")
                .contains("--health-cmd pg_isready --health-interval 1s --health-timeout 1s --health-retries 2 x")
        );
        assert!(run("Create plain").contains("--no-healthcheck"));
        assert!(!run("Create web").contains("--health"));
    }

    #[test]
    fn docker_gets_the_check_as_a_shell_line() {
        let mut stack = Stack::parse("s", CONDITIONS, &BTreeMap::new()).unwrap();
        stack.runtime = Runtime::Docker;
        let steps = every_step(&stack);
        let db = &steps.iter().find(|s| s.title == "Create db").unwrap().args;

        assert!(db.windows(2).any(|w| w == ["--health-cmd", "pg_isready"]));
    }

    #[test]
    fn a_service_waited_on_for_two_conditions_gets_both_waits() {
        let yaml = "
services:
  job:
    image: x
    restart: 'no'
    healthcheck: {test: [CMD, x], interval: 1s}
  a: {image: x, depends_on: {job: {condition: service_healthy}}}
  b: {image: x, depends_on: {job: {condition: service_completed_successfully}}}
";
        let stack = Stack::parse("s", yaml, &BTreeMap::new()).unwrap();
        let titles: Vec<String> = every_step(&stack)
            .into_iter()
            .map(|s| s.title)
            .filter(|title| title.starts_with("Start") || title.contains("waiting"))
            .collect();

        // And no last one: a job that has finished is not healthy any more.
        assert_eq!(
            titles,
            [
                "Start job",
                "job: waiting to be healthy",
                "Start a",
                "job: waiting to finish",
                "Start b",
            ]
        );
    }

    #[test]
    fn the_list_form_and_a_bare_mapping_only_order() {
        let yaml = "services: {a: {image: x, depends_on: {b: {}}}, b: {image: x, depends_on: [c]}, c: {image: x}}";
        let stack = Stack::parse("s", yaml, &BTreeMap::new()).unwrap();
        let titles: Vec<String> = every_step(&stack)
            .into_iter()
            .map(|s| s.title)
            .filter(|title| title.starts_with("Start") || title.contains("waiting"))
            .collect();

        assert_eq!(titles, ["Start c", "Start b", "Start a"]);
    }

    #[test]
    fn a_one_off_that_would_restart_is_warned_about() {
        let yaml = "services: {web: {image: x, depends_on: {migrate: {condition: service_completed_successfully}}}, migrate: {image: x}}";
        let stack = Stack::parse("s", yaml, &BTreeMap::new()).unwrap();

        assert!(stack.warnings.iter().any(|w| w.starts_with("migrate: others wait")));
    }

    #[test]
    fn bad_dependencies_and_checks_are_refused_before_anything_starts() {
        let refused = [
            "services: {a: {image: x, depends_on: {b: {condition: service_ready}}}, b: {image: x}}",
            "services: {a: {image: x, depends_on: {b: {condition: service_healthy}}}}",
            "services: {a: {image: x, depends_on: {b: {condition: service_healthy}}}, b: {image: x, depends_on: {a: {}}}}",
            "services: {a: {image: x, depends_on: [a]}}",
            "services: {a: {image: x, healthcheck: {test: [CURL, x]}}}",
            "services: {a: {image: x, healthcheck: {test: [CMD, x], interval: 5}}}",
            "services: {a: {image: x, depends_on: {b: service_healthy}}, b: {image: x}}",
            "services: {a: {image: x, depends_on: {b: {condition: service_healthy}}}, b: {image: x, healthcheck: {disable: true}}}",
            "services: {a: {image: x, depends_on: {b: {condition: service_healthy}}}, b: {image: x, healthcheck: {test: [NONE]}}}",
        ];

        for yaml in refused {
            assert!(Stack::parse("s", yaml, &BTreeMap::new()).is_err(), "{yaml}");
        }
    }

    #[test]
    fn images_are_told_without_every_variable() {
        let file = "services:\n  a:\n    image: x/a:${TAG}\n    environment: {P: '${P:?none}'}\n  b:\n    image: x/b:${B:?none}\n  c:\n    build: .\n";
        assert!(Stack::parse("web", file, &env()).is_err());

        let tag = BTreeMap::from([("TAG".to_owned(), "2".to_owned())]);
        assert_eq!(images(file, &tag), ["x/a:2", "x/b:${B:?none}"]);
        assert!(images("services: [", &tag).is_empty());
    }

    #[test]
    fn dollar_dollar_escapes() {
        let out = interpolate("a$$b ${X-def} $Y.", &BTreeMap::new(), &mut Vec::new()).unwrap();

        assert_eq!(out, "a$b def .");
    }
}
