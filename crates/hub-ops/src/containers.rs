use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

use crate::compose::Step;
use crate::database::Engine;
use crate::health::{State, Verdict, Wait};
use crate::inventory::STOPPED_BY_SIGNAL;
use crate::labels::{self, GROUP_LABEL, HELPER_LABEL, ICON_LABEL, NAME_LABEL, URL_LABEL};
use crate::steady::Crashes;
use crate::{OpsError, Result, Runtime, Target, is_valid_name, run_env};

const TIMEOUT: Duration = Duration::from_secs(60);
const DUMP_TIMEOUT: Duration = Duration::from_secs(60 * 60);
/// `t3 environment link` probes the peer and signs in to it, which can take a while.
const EXEC_TIMEOUT: Duration = Duration::from_secs(2 * 60);
const HEALTH_POLL: Duration = Duration::from_secs(1);
/// Rounds of removing helper containers before the hub gives up on them.
const HELPER_ATTEMPTS: u32 = 4;
const HELPER_PAUSE: Duration = Duration::from_millis(500);
/// How long a container without a check has to run, for a caller that has no setting for it.
const WATCH: Duration = Duration::from_secs(5);
/// Inspects of a waited-on container that may fail in a row before the wait gives up.
const INSPECT_ATTEMPTS: u32 = 5;
/// A look that got less than this because the wait was over says nothing about its machine.
const FAIR_LOOK: Duration = Duration::from_secs(5);

/// What a tar of one file has besides the file: headers, and blocks of nothing at its end.
const TAR_OVERHEAD: usize = 64 * 1024;

/// The container engine of one machine. Locally it runs the `podman` binary; remotely it runs
/// the server's `podman` or `docker` over SSH.
#[derive(Debug, Clone)]
pub struct Containers {
    target: Target,
    runtime: Runtime,
    /// What runs in place of the runtime's own program on this machine.
    program: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Container {
    pub id: String,
    pub name: String,
    pub image: String,
    /// The image's full ID, without Docker's `sha256:`.
    pub image_id: String,
    pub state: String,
    pub status: String,
    /// Not for the pages: a label can hold a password hash.
    #[serde(skip)]
    pub labels: BTreeMap<String, String>,
    pub ports: Vec<String>,
    /// How its last run ended; 0 while it runs.
    #[serde(skip)]
    pub exit_code: i64,
    /// How often its restart policy started it again.
    #[serde(skip)]
    pub restarts: i64,
    /// When it was last started, as the engine writes it. Only good for telling two starts apart.
    #[serde(skip)]
    pub started_at: String,
}

impl Container {
    pub fn is_running(&self) -> bool {
        self.state == "running"
    }

    /// Whether a process of it may be at work: it runs, or its engine is about to start it again.
    /// Podman has no word for the moments between two tries, so see `Standstill`.
    pub fn is_up(&self) -> bool {
        matches!(self.state.as_str(), "running" | "restarting" | "stopping")
    }

    /// How it is, as the panel names it. The list has no health of its own, only the engine's words:
    /// "Up 2 hours (unhealthy)", and "seconds" for what happened within a minute.
    pub fn condition(&self) -> &str {
        let failed = self.exit_code != 0 && !STOPPED_BY_SIGNAL.contains(&self.exit_code);
        let just_now = self.restarts > 0 && self.status.contains("second");

        match self.state.as_str() {
            "running" if just_now => "restarting",
            "running" if self.status.ends_with("(unhealthy)") => "unhealthy",
            // Podman's "(starting)", Docker's "(health: starting)".
            "running" if self.status.ends_with("starting)") => "starting",
            "exited" | "stopped" if failed && just_now => "restarting",
            "exited" | "stopped" if failed => "failed",
            "stopped" => "exited",
            "configured" | "initialized" if self.restarts > 0 => "restarting",
            "configured" | "initialized" => "created",
            state => state,
        }
    }

    /// A container that advertises a web address, through Rizzy's own labels or Homepage's...
    pub fn service(&self) -> Option<Service> {
        let url = self.label(&[URL_LABEL, "homepage.href"])?;

        Some(Service {
            name: self
                .label(&[NAME_LABEL, "homepage.name"])
                .unwrap_or(&self.name)
                .to_owned(),
            url: url.to_owned(),
            group: self
                .label(&[GROUP_LABEL, "homepage.group"])
                .unwrap_or("Services")
                .to_owned(),
            icon: self.label(&[ICON_LABEL, "homepage.icon"]).map(str::to_owned),
            logo: None,
            status: self.condition().to_owned(),
        })
    }

    fn label(&self, keys: &[&str]) -> Option<&str> {
        keys.iter()
            .find_map(|key| self.labels.get(*key))
            .map(String::as_str)
            .filter(|v| !v.is_empty())
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Service {
    pub name: String,
    pub url: String,
    pub group: String,
    pub icon: Option<String>,
    /// As in `Display`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logo: Option<String>,
    /// Its container's `condition`.
    pub status: String,
}

/// What a plain `rmi` did to an image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageRemoval {
    Removed,
    /// Gone already.
    Missing,
    /// The engine refused: a container still uses it, or it carries more than one name.
    Kept(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Start,
    Stop,
    Restart,
    Remove,
}

impl Action {
    fn args(self) -> &'static [&'static str] {
        match self {
            Action::Start => &["start"],
            Action::Stop => &["stop"],
            Action::Restart => &["restart"],
            Action::Remove => &["rm", "--force"],
        }
    }
}

/// What `run` needs to start a long-lived container.
#[derive(Debug, Clone, Default)]
pub struct RunSpec {
    pub name: String,
    pub image: String,
    pub publish: Vec<String>,
    pub env: Vec<(String, String)>,
    pub volumes: Vec<String>,
    pub labels: Vec<(String, String)>,
    pub workdir: Option<String>,
    pub command: Vec<String>,
}

impl Containers {
    pub fn new(target: Target, runtime: Runtime) -> Self {
        Self {
            target,
            runtime,
            program: None,
        }
    }

    /// The hub's own machine, which the installer sets up with Podman.
    pub fn local() -> Self {
        Self::new(Target::Local, Runtime::Podman)
    }

    /// Like `local`, with another program in Podman's place: its full path, or a test's stand-in.
    pub fn local_through(podman: impl Into<PathBuf>) -> Self {
        Self {
            program: Some(podman.into()),
            ..Self::local()
        }
    }

    pub fn runtime(&self) -> Runtime {
        self.runtime
    }

    pub(crate) fn target(&self) -> &Target {
        &self.target
    }

    /// The engine's command on its machine.
    pub(crate) fn command_name(&self) -> Cow<'_, str> {
        match &self.program {
            Some(program) => program.to_string_lossy(),
            None => self.runtime.program().into(),
        }
    }

    pub async fn version(&self) -> Result<String> {
        let out = self.run(&["version", "--format", "{{.Client.Version}}"]).await?;

        Ok(out.trim().to_owned())
    }

    /// Whether containers find each other by name on this network, which has to be there.
    pub async fn has_dns(&self, network: &str) -> Result<bool> {
        if !self.runtime.may_lack_dns() {
            return Ok(true);
        }
        check_name(network)?;
        let out = self
            .run(&["network", "inspect", "--format", "{{.DNSEnabled}}", network])
            .await?;

        Ok(out.trim() != "false")
    }

    pub async fn containers(&self) -> Result<Vec<Container>> {
        self.list(None).await
    }

    async fn list(&self, filter: Option<&str>) -> Result<Vec<Container>> {
        let filter: Vec<&str> = filter.map(|filter| vec!["--filter", filter]).unwrap_or_default();
        if self.runtime.lists_in_full() {
            let out = self
                .run(&[&["ps", "--all"], filter.as_slice(), &["--format", "json"]].concat())
                .await?;
            return parse_containers(&out);
        }

        // Docker's `ps` prints labels as one comma-joined string, which a comma in a value
        // breaks; `inspect` has them as a map, and `ps` has the status line `inspect` lacks.
        let listed = self
            .run(
                &[
                    &["ps", "--all", "--no-trunc"],
                    filter.as_slice(),
                    &["--format", DOCKER_PS],
                ]
                .concat(),
            )
            .await?;
        let statuses: BTreeMap<&str, &str> = listed.lines().filter_map(|line| line.split_once('|')).collect();
        if statuses.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<&str> = statuses.keys().copied().collect();
        let inspected = self
            .run(&[&["inspect", "--type", "container"], ids.as_slice()].concat())
            .await?;

        parse_docker_containers(&inspected, &statuses)
    }

    pub async fn logs(&self, name: &str, tail: u32) -> Result<String> {
        check_name(name)?;
        let tail = tail.to_string();

        self.run_merged(&["logs", "--timestamps", "--tail", &tail, name]).await
    }

    pub async fn act(&self, name: &str, action: Action) -> Result<()> {
        check_name(name)?;
        let mut args = action.args().to_vec();
        args.push(name);

        self.run(&args).await.map(drop)
    }

    pub async fn run_detached(&self, spec: &RunSpec) -> Result<String> {
        check_name(&spec.name)?;

        if !self.runtime.replaces_by_itself() {
            let _ = self.exec(&["rm", "--force", &spec.name]).await;
        }
        // `always`, not `unless-stopped`: after a reboot podman-restart.service starts only `always`.
        let mut args = self.runtime.run_detached();
        args.extend(["--restart", "always", "--name", &spec.name].map(String::from));
        for port in &spec.publish {
            args.extend(["--publish".into(), port.clone()]);
        }
        for (key, value) in &spec.env {
            args.extend(["--env".into(), format!("{key}={value}")]);
        }
        for volume in &spec.volumes {
            args.extend(["--volume".into(), volume.clone()]);
        }
        for (key, value) in &spec.labels {
            args.extend(["--label".into(), format!("{key}={value}")]);
        }
        if let Some(workdir) = &spec.workdir {
            args.extend(["--workdir".into(), workdir.clone()]);
        }
        args.push(spec.image.clone());
        args.extend(spec.command.iter().cloned());

        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = self.run(&refs).await?;

        Ok(out.trim().to_owned())
    }

    /// Runs a command inside a running container and returns what it printed to stdout.
    pub async fn exec_in(&self, container: &str, command: &[&str]) -> Result<String> {
        self.exec_in_as(container, None, command).await
    }

    /// `exec_in` as another user of the container, such as `git` in Forgejo's image.
    pub async fn exec_in_as(&self, container: &str, user: Option<&str>, command: &[&str]) -> Result<String> {
        check_name(container)?;
        let mut args = vec!["exec"];
        if let Some(user) = user {
            check_name(user)?;
            args.extend(["--user", user]);
        }
        args.push(container);
        args.extend_from_slice(command);
        let output = self.exec_for(&args, EXEC_TIMEOUT).await?;

        if !output.status.success() {
            let mut text = String::from_utf8_lossy(&output.stderr).into_owned();
            text.push_str(&String::from_utf8_lossy(&output.stdout));
            return Err(OpsError::Failed {
                program: self.runtime.program().into(),
                stderr: text.trim().to_owned(),
            });
        }

        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    /// `exec_in_as` for a command that reads its secrets from stdin, where no process list
    /// shows them. A failure ends with what the command said last on stderr.
    pub async fn exec_with_input(
        &self,
        container: &str,
        user: Option<&str>,
        command: &[&str],
        input: &str,
    ) -> Result<String> {
        check_name(container)?;
        let mut args = vec!["exec", "--interactive"];
        if let Some(user) = user {
            check_name(user)?;
            args.extend(["--user", user]);
        }
        args.push(container);
        args.extend_from_slice(command);
        let command = self.command(&args)?;
        let output = self.fed(command, input, EXEC_TIMEOUT).await?;

        if !output.status.success() {
            let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
            text.push_str(&String::from_utf8_lossy(&output.stderr));
            return Err(OpsError::Failed {
                program: self.runtime.program().into(),
                stderr: text.trim().to_owned(),
            });
        }

        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    /// The containers a deployed stack owns, by name.
    pub async fn stack_containers(&self, stack: &str) -> Result<Vec<Container>> {
        check_name(stack)?;
        let filter = format!("label={}={stack}", crate::compose::STACK_LABEL);

        self.list(Some(&filter)).await
    }

    /// Ends every helper container (`rizzy.helper`) on these volumes, and with it the files or
    /// terminal somebody has open there. Once it returns `Ok`, none of them can write any more.
    /// The hub's own work there ends too: only for whoever has claimed what the volumes belong to.
    pub async fn remove_helpers(&self, volumes: &[String]) -> Result<()> {
        self.end_helpers(volumes, |_| true).await
    }

    /// Ends the files and terminals somebody has open on these volumes, and not what the hub does
    /// there itself: another service that has the volume may be in the middle of its backup or restore.
    pub async fn close_files(&self, volumes: &[String]) -> Result<()> {
        self.end_helpers(volumes, |helper| !helper.name.starts_with(labels::WORK_HELPER))
            .await
    }

    async fn end_helpers(&self, volumes: &[String], ends: impl Fn(&Container) -> bool) -> Result<()> {
        let mut refusal = None;

        for attempt in 0..=HELPER_ATTEMPTS {
            if attempt > 0 {
                tokio::time::sleep(HELPER_PAUSE).await;
            }
            let mut helpers = match self.helpers_on(volumes).await {
                Ok(helpers) => helpers,
                // One ended by itself between Docker's two answers.
                Err(OpsError::Failed { stderr, .. }) if self.runtime.no_such_container(&stderr) => continue,
                Err(error) => return Err(error),
            };
            helpers.retain(&ends);
            if helpers.is_empty() {
                return Ok(());
            }
            if attempt == HELPER_ATTEMPTS {
                break;
            }
            refusal = None;
            for helper in helpers {
                // One that ends by itself meanwhile can't be removed; the next look tells.
                if let Err(error) = self.act(&helper.id, Action::Remove).await {
                    refusal = Some(error);
                }
            }
        }

        Err(refusal.unwrap_or_else(|| OpsError::Failed {
            program: self.runtime.program().into(),
            stderr: "a helper container on the volume could not be removed".into(),
        }))
    }

    /// Asked volume by volume, so helpers on other volumes that come and go don't matter.
    async fn helpers_on(&self, volumes: &[String]) -> Result<Vec<Container>> {
        let mut helpers = Vec::new();
        for volume in volumes {
            check_name(volume)?;
            let labelled = self.list(Some(&format!("label={HELPER_LABEL}={volume}"))).await?;
            helpers.extend(
                labelled
                    .into_iter()
                    .filter(|container| labels::is_helper(&container.name, &container.labels)),
            );
        }

        Ok(helpers)
    }

    /// Removes an image unless anything still uses it. Never forced, so the engine refuses an
    /// image that any container, of any stack, was created from.
    pub async fn remove_image(&self, id: &str) -> Result<ImageRemoval> {
        check_name(id)?;

        match self.run_merged(&["rmi", id]).await {
            Ok(_) => Ok(ImageRemoval::Removed),
            Err(OpsError::Failed { stderr, .. }) if self.runtime.no_such_image(&stderr) => Ok(ImageRemoval::Missing),
            Err(OpsError::Failed { stderr, .. }) => Ok(ImageRemoval::Kept(stderr)),
            Err(error) => Err(error),
        }
    }

    /// Which of these image IDs the machine no longer has.
    pub async fn missing_images(&self, ids: &[String]) -> Result<Vec<String>> {
        let mut missing = Vec::new();
        for id in ids {
            check_name(id)?;
            match self.run(&["image", "inspect", "--format", "{{.Id}}", id]).await {
                Ok(_) => {}
                Err(OpsError::Failed { stderr, .. }) if self.runtime.no_such_image(&stderr) => missing.push(id.clone()),
                Err(error) => return Err(error),
            }
        }

        Ok(missing)
    }

    /// Runs one step of a deploy, stop or removal and returns what it printed.
    pub async fn step(&self, step: &Step) -> Result<String> {
        if let Some(wait) = &step.wait {
            return self.wait(wait, WATCH).await;
        }
        let output = if step.env.is_empty() {
            let args: Vec<&str> = step.args.iter().map(String::as_str).collect();
            self.exec_for(&args, step.timeout).await?
        } else {
            self.run_with_env(step).await?
        };
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&output.stderr));

        if output.status.success() {
            Ok(text)
        } else {
            Err(OpsError::Failed {
                program: self.runtime.program().into(),
                stderr: text.trim().to_owned(),
            })
        }
    }

    /// One file of a container, whether it runs or not. Fails for anything but a plain file of at
    /// most `limit` bytes, and never reads much more than that.
    pub async fn copy_out(&self, container: &str, path: &str, limit: usize) -> Result<Vec<u8>> {
        check_name(container)?;
        if !path.starts_with('/') || path.contains(|c: char| c.is_control()) {
            return Err(OpsError::Invalid {
                what: "path in a container",
                value: path.to_owned(),
            });
        }
        let source = format!("{container}:{path}");
        let mut command = self.command(&[self.runtime.copy_out(), &[&source, "-"]].concat())?;
        command.stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);

        let mut child = command.spawn().map_err(|source| self.spawn_error(source))?;
        let stdout = child.stdout.take().expect("stdout is piped");
        let most = limit + TAR_OVERHEAD;
        let copied = async {
            let mut archive = Vec::new();
            stdout.take(most as u64).read_to_end(&mut archive).await?;
            if archive.len() < most {
                let output = child.wait_with_output().await?;
                if !output.status.success() {
                    return Err(OpsError::Failed {
                        program: self.runtime.program().into(),
                        stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
                    });
                }
            }
            Ok(archive)
        };
        let archive = tokio::time::timeout(TIMEOUT, copied)
            .await
            .map_err(|_| OpsError::TimedOut {
                program: self.program().into(),
            })??;

        only_file(&archive, limit).map_err(|reason| OpsError::Failed {
            program: format!("{} cp", self.runtime.program()),
            stderr: format!("{path} {reason}"),
        })
    }

    /// Writes a consistent dump of a database container to `path` and returns its size. The
    /// file is removed again when the dump fails, so a half-written dump is never mistaken
    /// for a backup.
    pub async fn dump(&self, container: &str, engine: Engine, path: &Path) -> Result<u64> {
        let script = engine.dump_script().ok_or_else(|| no_dump(engine))?;

        self.dump_with(container, script, path).await
    }

    /// Like `dump`, with one of this crate's fixed scripts, such as `HUB_MARIADB_DUMP`.
    pub async fn dump_with(&self, container: &str, script: &'static str, path: &Path) -> Result<u64> {
        check_name(container)?;
        let file = std::fs::File::create(path)?;
        let mut command = self.command(&["exec", container, "sh", "-c", script])?;
        command.stdout(file).stderr(Stdio::piped());

        let result = match self.spawned_output(command, DUMP_TIMEOUT).await {
            Ok(output) if output.status.success() => Ok(()),
            Ok(output) => Err(OpsError::Failed {
                program: format!("{} exec", self.runtime.program()),
                stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
            }),
            Err(error) => Err(error),
        };
        if let Err(error) = result {
            let _ = tokio::fs::remove_file(path).await;
            return Err(error);
        }

        Ok(tokio::fs::metadata(path).await?.len())
    }

    /// Feeds the file at `path` to one of this crate's fixed load scripts inside the container
    /// and returns what the tool complained about while still succeeding.
    pub async fn load(&self, container: &str, script: &'static str, path: &Path) -> Result<String> {
        check_name(container)?;
        let file = std::fs::File::open(path)?;
        let mut command = self.command(&["exec", "--interactive", container, "sh", "-c", script])?;
        command.stdin(file).stdout(Stdio::null()).stderr(Stdio::piped());

        let output = self.spawned_output(command, DUMP_TIMEOUT).await?;
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if !output.status.success() {
            return Err(OpsError::Failed {
                program: format!("{} exec", self.runtime.program()),
                stderr,
            });
        }

        Ok(stderr)
    }

    /// Polls a container until it is healthy or has finished, as `wait` asks, and fails as
    /// soon as it can't get there. `needs` is how long one without a check has to run. Only looks, so
    /// it can be dropped at any moment.
    pub async fn wait(&self, wait: &Wait, needs: Duration) -> Result<String> {
        check_name(&wait.container)?;
        let started = tokio::time::Instant::now();
        let deadline = started + wait.limit;
        let mut last: Option<State> = None;
        let mut failures = 0;
        let mut silence = None;
        let mut crashes = Crashes::default();

        loop {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            if left.is_zero() {
                // What was seen before the machine went silent is no verdict on the container either.
                return Err(match silence {
                    Some(error) => wait.unseen(&format!("could not be inspected when its time ran out: {error}")),
                    None => wait.timed_out(last.as_ref(), self.runtime),
                });
            }

            // Bounded by the time left, so a slow call can't let a deploy through late.
            match self.inspect_state(&wait.container, left.min(TIMEOUT)).await {
                Ok(state) => {
                    failures = 0;
                    silence = None;
                    match wait.judge(&state, &mut crashes, needs, tokio::time::Instant::now()) {
                        Verdict::Done => {
                            let waited = started.elapsed().as_secs();
                            return Ok(format!("{}: {} after {waited}s", wait.service, wait.until.done()));
                        }
                        Verdict::Failed(reason) => return Err(wait.failed(&reason, &state)),
                        Verdict::Waiting => last = Some(state),
                    }
                }
                Err(OpsError::TimedOut { .. }) if left < FAIR_LOOK => {}
                // A dropped SSH connection or a busy engine is no verdict on the container.
                Err(error) => {
                    failures += 1;
                    if failures >= INSPECT_ATTEMPTS {
                        return Err(wait.unseen(&format!("could not be inspected {failures} times in a row: {error}")));
                    }
                    silence = Some(error);
                }
            }
            tokio::time::sleep(HEALTH_POLL.min(deadline.saturating_duration_since(tokio::time::Instant::now()))).await;
        }
    }

    /// Everything the engine knows about one container; `None` when there is no such container.
    pub async fn inspect(&self, container: &str) -> Result<Option<serde_json::Value>> {
        check_name(container)?;
        match self.run(&["inspect", "--type", "container", container]).await {
            Ok(json) => serde_json::from_str::<Vec<serde_json::Value>>(&json)
                .map(|found| found.into_iter().next())
                .map_err(|error| OpsError::Parse {
                    program: format!("{} inspect", self.runtime.program()),
                    message: error.to_string(),
                }),
            Err(OpsError::Failed { stderr, .. }) if self.runtime.no_such_container(&stderr) => Ok(None),
            Err(error) => Err(error),
        }
    }

    async fn inspect_state(&self, container: &str, timeout: Duration) -> Result<State> {
        let output = self
            .exec_for(&["inspect", "--type", "container", container], timeout)
            .await?;
        if !output.status.success() {
            return Err(OpsError::Failed {
                program: self.runtime.program().into(),
                stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
            });
        }

        State::parse(&String::from_utf8_lossy(&output.stdout), self.runtime).map_err(|message| OpsError::Parse {
            program: format!("{} inspect", self.runtime.program()),
            message,
        })
    }

    /// Waits until the engine's ready script succeeds in the container, or `timeout` passes.
    pub async fn wait_ready(&self, container: &str, engine: Engine, timeout: Duration) -> Result<()> {
        check_name(container)?;
        let script = engine.ready_script().ok_or_else(|| no_dump(engine))?;
        let deadline = tokio::time::Instant::now() + timeout;

        loop {
            let ready = self
                .exec(&["exec", container, "sh", "-c", script])
                .await
                .is_ok_and(|output| output.status.success());
            if ready {
                return Ok(());
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(OpsError::TimedOut {
                    program: format!("{} start-up", engine.label()),
                });
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }

    pub(crate) async fn run(&self, args: &[&str]) -> Result<String> {
        let output = self.exec(args).await?;

        if !output.status.success() {
            return Err(OpsError::Failed {
                program: self.runtime.program().into(),
                stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
            });
        }

        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    async fn run_merged(&self, args: &[&str]) -> Result<String> {
        let output = self.exec(args).await?;
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&output.stderr));

        if !output.status.success() {
            return Err(OpsError::Failed {
                program: self.runtime.program().into(),
                stderr: text.trim().to_owned(),
            });
        }

        Ok(text)
    }

    pub(crate) async fn exec(&self, args: &[&str]) -> Result<std::process::Output> {
        self.exec_for(args, TIMEOUT).await
    }

    pub(crate) async fn exec_for(&self, args: &[&str], timeout: Duration) -> Result<std::process::Output> {
        let command = self.command(args)?;

        self.output(command, timeout).await
    }

    /// Runs a `run` step whose container gets an environment, as `run_env` hands it over.
    async fn run_with_env(&self, step: &Step) -> Result<std::process::Output> {
        let run = run_env::prepare(&step.args, &step.env)?;
        let args: Vec<&str> = run.args.iter().map(String::as_str).collect();

        match &self.target {
            Target::Local => {
                let mut command = self.command(&args)?;
                command.envs(run.exports.iter().map(|(key, value)| (key, value)));
                self.fed(command, &run.file, step.timeout).await
            }
            Target::Remote(ssh) => {
                let mut remote = vec!["sh", "-c", run_env::REMOTE_SCRIPT, "sh", self.runtime.program()];
                remote.extend(args);
                let command = ssh.command(&remote)?;
                self.fed(command, &run_env::remote_input(&run), step.timeout).await
            }
        }
    }

    /// The output of a command that gets `input` on its stdin.
    pub(crate) async fn fed(
        &self,
        mut command: Command,
        input: impl AsRef<[u8]>,
        timeout: Duration,
    ) -> Result<std::process::Output> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|source| self.spawn_error(source))?;
        let stdin = child.stdin.take();
        let feed = async move {
            if let Some(mut stdin) = stdin {
                // A command that ended early closes its end; its own error says why.
                let _ = stdin.write_all(input.as_ref()).await;
            }
        };

        let (_, output) = tokio::time::timeout(timeout, async { tokio::join!(feed, child.wait_with_output()) })
            .await
            .map_err(|_| OpsError::TimedOut {
                program: self.program().into(),
            })?;

        Ok(output?)
    }

    pub(crate) fn is_local(&self) -> bool {
        matches!(self.target, Target::Local)
    }

    /// Its stdin is empty unless the caller gives it one. Inherited, a hub started from a
    /// terminal would have every `ssh` waiting for what is typed there.
    pub(crate) fn command(&self, args: &[&str]) -> Result<Command> {
        let mut command = match &self.target {
            Target::Local => {
                let mut command = match &self.program {
                    Some(program) => Command::new(program),
                    None => Command::new(self.runtime.program()),
                };
                command.args(args).kill_on_drop(true);
                command
            }
            Target::Remote(ssh) => {
                let mut remote = vec![self.runtime.program()];
                remote.extend_from_slice(args);
                ssh.command(&remote)?
            }
        };
        command.stdin(Stdio::null());

        Ok(command)
    }

    /// Like `command`, for a terminal the caller owns.
    pub(crate) fn interactive(&self, args: &[&str]) -> Result<Command> {
        match &self.target {
            Target::Local => self.command(args),
            Target::Remote(ssh) => ssh.interactive_command(&[&[self.runtime.program()], args].concat()),
        }
    }

    /// Like `output`, but keeps the stdout the command was given instead of capturing it.
    pub(crate) async fn spawned_output(&self, mut command: Command, timeout: Duration) -> Result<std::process::Output> {
        let child = command.spawn().map_err(|source| OpsError::Spawn {
            program: self.program().into(),
            source,
        })?;

        tokio::time::timeout(timeout, child.wait_with_output())
            .await
            .map_err(|_| OpsError::TimedOut {
                program: self.program().into(),
            })?
            .map_err(OpsError::Io)
    }

    pub(crate) fn spawn_error(&self, source: std::io::Error) -> OpsError {
        OpsError::Spawn {
            program: self.program().into(),
            source,
        }
    }

    pub(crate) fn program(&self) -> &'static str {
        if matches!(self.target, Target::Local) {
            self.runtime.program()
        } else {
            "ssh"
        }
    }

    async fn output(&self, mut command: Command, timeout: Duration) -> Result<std::process::Output> {
        let program = self.program();

        tokio::time::timeout(timeout, command.output())
            .await
            .map_err(|_| OpsError::TimedOut {
                program: program.into(),
            })?
            .map_err(|source| OpsError::Spawn {
                program: program.into(),
                source,
            })
    }
}

fn no_dump(engine: Engine) -> OpsError {
    OpsError::Invalid {
        what: "dump",
        value: format!("{} has none, its data is copied with its volume", engine.label()),
    }
}

/// The file in a tar of one, which may have been cut off after `limit` bytes and some.
fn only_file(archive: &[u8], limit: usize) -> std::result::Result<Vec<u8>, String> {
    let unreadable = |error: std::io::Error| format!("could not be read: {error}");
    let mut archive = tar::Archive::new(archive);
    let mut entry = archive
        .entries()
        .and_then(|mut entries| entries.next().transpose())
        .map_err(unreadable)?
        .ok_or("is not there")?;

    if !matches!(
        entry.header().entry_type(),
        tar::EntryType::Regular | tar::EntryType::Continuous
    ) {
        return Err("is not a file".into());
    }
    if entry.size() > limit as u64 {
        return Err(format!("is larger than {} KB", limit / 1024));
    }
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut entry, &mut bytes).map_err(unreadable)?;
    if bytes.len() as u64 != entry.size() {
        return Err("was cut off on its way".into());
    }

    Ok(bytes)
}

pub(crate) fn check_name(name: &str) -> Result<()> {
    if is_valid_name(name) {
        Ok(())
    } else {
        Err(OpsError::Invalid {
            what: "container name",
            value: name.to_owned(),
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawContainer {
    id: String,
    #[serde(default)]
    names: Vec<String>,
    #[serde(default)]
    image: String,
    #[serde(default, rename = "ImageID")]
    image_id: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    labels: Option<BTreeMap<String, String>>,
    #[serde(default)]
    ports: Option<Vec<RawPort>>,
    #[serde(default)]
    exit_code: i64,
    #[serde(default)]
    restarts: i64,
    #[serde(default)]
    started_at: i64,
}

#[derive(Deserialize)]
struct RawPort {
    #[serde(default)]
    host_ip: String,
    #[serde(default)]
    host_port: u16,
    #[serde(default)]
    container_port: u16,
    #[serde(default = "one")]
    range: u16,
    #[serde(default)]
    protocol: String,
}

fn one() -> u16 {
    1
}

impl RawPort {
    fn describe(&self) -> String {
        let ip = if self.host_ip.is_empty() {
            "0.0.0.0"
        } else {
            &self.host_ip
        };
        let span = |start: u16| match self.range {
            0 | 1 => start.to_string(),
            n => format!("{start}-{}", start.saturating_add(n - 1)),
        };

        format!(
            "{ip}:{}->{}/{}",
            span(self.host_port),
            span(self.container_port),
            self.protocol
        )
    }
}

/// Full ID and status line of each container, one per line.
const DOCKER_PS: &str = "{{.ID}}|{{.Status}}";

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct DockerContainer {
    id: String,
    #[serde(default)]
    name: String,
    /// The image's ID; `Config.Image` is the name it was run as.
    #[serde(default)]
    image: String,
    #[serde(default)]
    config: DockerConfig,
    #[serde(default)]
    state: DockerState,
    #[serde(default)]
    network_settings: DockerNetwork,
    #[serde(default)]
    restart_count: i64,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase")]
struct DockerConfig {
    #[serde(default)]
    image: String,
    #[serde(default)]
    labels: Option<BTreeMap<String, String>>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase")]
struct DockerState {
    #[serde(default)]
    status: String,
    #[serde(default)]
    exit_code: i64,
    #[serde(default)]
    started_at: String,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase")]
struct DockerNetwork {
    /// `80/tcp` to where it is published; `null` for a port that is only exposed.
    #[serde(default)]
    ports: Option<PortMap>,
}

pub(crate) type PortMap = BTreeMap<String, Option<Vec<PortBinding>>>;

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct PortBinding {
    #[serde(default)]
    host_ip: String,
    #[serde(default)]
    host_port: String,
}

/// `0.0.0.0:8080->80/tcp` for every published port of an `inspect`.
pub(crate) fn published(ports: PortMap) -> Vec<String> {
    ports
        .into_iter()
        .flat_map(|(port, bindings)| {
            bindings
                .unwrap_or_default()
                .into_iter()
                // Docker publishes on IPv6 as well; the IPv4 line says the same.
                .filter(|binding| !binding.host_ip.contains(':'))
                .map(move |binding| {
                    let ip = match binding.host_ip.as_str() {
                        "" => "0.0.0.0",
                        ip => ip,
                    };
                    let (inside, protocol) = port.split_once('/').unwrap_or((&port, "tcp"));
                    format!("{ip}:{}->{inside}/{protocol}", binding.host_port)
                })
        })
        .collect()
}

fn parse_docker_containers(json: &str, statuses: &BTreeMap<&str, &str>) -> Result<Vec<Container>> {
    let raw: Vec<DockerContainer> = serde_json::from_str(json).map_err(|error| OpsError::Parse {
        program: "docker inspect".into(),
        message: error.to_string(),
    })?;

    Ok(raw
        .into_iter()
        .map(|c| {
            let ports = published(c.network_settings.ports.unwrap_or_default());

            Container {
                name: c.name.trim_start_matches('/').to_owned(),
                status: statuses.get(c.id.as_str()).copied().unwrap_or_default().to_owned(),
                id: c.id,
                image: c.config.image,
                image_id: bare_id(&c.image),
                state: c.state.status,
                labels: c.config.labels.unwrap_or_default(),
                ports,
                exit_code: c.state.exit_code,
                restarts: c.restart_count,
                started_at: c.state.started_at,
            }
        })
        .collect())
}

pub(crate) fn bare_id(id: &str) -> String {
    id.trim_start_matches("sha256:").to_owned()
}

/// The images the `before` containers ran that none of the `after` ones do: what a deploy
/// replaced.
pub fn replaced_images(before: &[Container], after: &[Container]) -> Vec<String> {
    let kept: std::collections::BTreeSet<&str> = after.iter().map(|c| c.image_id.as_str()).collect();
    let mut replaced: Vec<String> = before
        .iter()
        .map(|c| c.image_id.clone())
        .filter(|id| !id.is_empty() && !kept.contains(id.as_str()))
        .collect();
    replaced.sort();
    replaced.dedup();
    replaced
}

fn parse_containers(json: &str) -> Result<Vec<Container>> {
    if json.trim().is_empty() {
        return Ok(Vec::new());
    }

    let raw: Vec<RawContainer> = serde_json::from_str(json).map_err(|error| OpsError::Parse {
        program: "podman ps".into(),
        message: error.to_string(),
    })?;

    Ok(raw
        .into_iter()
        .map(|c| Container {
            name: c
                .names
                .first()
                .cloned()
                .unwrap_or_else(|| c.id.chars().take(12).collect()),
            id: c.id,
            image: c.image,
            image_id: bare_id(&c.image_id),
            state: c.state,
            status: c.status,
            labels: c.labels.unwrap_or_default(),
            ports: c.ports.unwrap_or_default().into_iter().map(|p| p.describe()).collect(),
            exit_code: c.exit_code,
            restarts: c.restarts,
            started_at: c.started_at.to_string(),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PS: &str = r#"[
      {"Id":"abc123","Names":["grafana"],"Image":"docker.io/grafana/grafana:latest","ImageID":"5f1e","State":"running",
       "Status":"Up 2 hours","Labels":{"rizzy.url":"http://grafana.lan","rizzy.name":"Grafana"},
       "Ports":[{"host_ip":"","container_port":3000,"host_port":3000,"range":1,"protocol":"tcp"},
                {"host_ip":"10.213.7.1","container_port":25565,"host_port":25565,"range":3,"protocol":"udp"}]},
      {"Id":"def456","Names":["db"],"Image":"postgres","State":"exited","ExitCode":2,"Restarts":4,
       "StartedAt":1798252112,"Status":"Exited (2)","Labels":null,"Ports":null}
    ]"#;

    /// Proves nothing where the tests themselves run without a stdin, as in CI.
    #[tokio::test]
    async fn a_command_does_not_wait_on_the_hubs_own_stdin() {
        let containers = Containers::local_through("readlink");
        let output = containers.exec(&["/proc/self/fd/0"]).await.unwrap();

        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "/dev/null");
    }

    /// The stand-in engine in a folder of its own, with these helper containers.
    fn engine_with_helpers(runtime: Runtime, name: &str, helpers: &[(&str, &str)]) -> (Containers, PathBuf) {
        let dir = std::env::temp_dir().join(format!("rizzy-helpers-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for folder in ["helpers", "named", "busy", "ending"] {
            std::fs::create_dir_all(dir.join(folder)).unwrap();
        }
        for (id, volume) in helpers {
            std::fs::write(dir.join("helpers").join(id), volume).unwrap();
        }
        // A link: a script written here could still be open for writing when it is run.
        let program = dir.join(runtime.program());
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/engine-with-helpers");
        std::os::unix::fs::symlink(script, &program).unwrap();
        let engine = Containers {
            runtime,
            ..Containers::local_through(program)
        };

        (engine, dir)
    }

    /// A machine that can't be asked at the end says nothing about the container it was asked about before.
    #[tokio::test]
    async fn a_wait_whose_machine_goes_silent_blames_nobody() {
        let dir = std::env::temp_dir().join(format!("rizzy-silent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/engine-that-falls-silent");
        std::os::unix::fs::symlink(script, dir.join("podman")).unwrap();
        let state = dir.join("state");
        let engine = Containers::local_through(dir.join("podman"));
        let wait = Wait {
            service: "db".into(),
            container: "wiki-db".into(),
            until: crate::Until::Healthy,
            limit: Duration::from_millis(2500),
            check: None,
            is_needed: false,
            may_end: false,
            patience: None,
        };

        for falls_silent in [false, true] {
            let starting = r#"[{"State":{"Status":"running","Running":true,"Health":{"Status":"starting","Log":[{"ExitCode":1}]}}}]"#;
            std::fs::write(&state, starting).unwrap();
            let silence = async {
                tokio::time::sleep(Duration::from_millis(700)).await;
                if falls_silent {
                    std::fs::remove_file(&state).unwrap();
                }
            };
            let (ended, ()) = tokio::join!(engine.wait(&wait, Duration::ZERO), silence);
            let error = ended.unwrap_err();

            assert_eq!(matches!(error, OpsError::Unseen { .. }), falls_silent, "{error:?}");
            assert_eq!(
                error.to_string().contains("the connection was lost"),
                falls_silent,
                "{error}"
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn helpers_left(dir: &Path) -> Vec<String> {
        let mut left: Vec<String> = std::fs::read_dir(dir.join("helpers"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        left
    }

    #[tokio::test]
    async fn helpers_are_removed_from_the_named_volumes_only() {
        for runtime in [Runtime::Podman, Runtime::Docker] {
            let helpers = [("a1", "wiki_data"), ("b2", "wiki_data"), ("c3", "shop_data")];
            let (engine, dir) = engine_with_helpers(runtime, &format!("named-{}", runtime.program()), &helpers);
            // The last round of removals still counts.
            std::fs::write(dir.join("busy/a1"), "3").unwrap();

            engine
                .remove_helpers(&["wiki_data".into(), "wiki_cache".into()])
                .await
                .unwrap();

            assert_eq!(helpers_left(&dir), ["c3"]);
            let calls = std::fs::read_to_string(dir.join("calls")).unwrap();
            let removals: Vec<&str> = calls.lines().filter(|call| call.starts_with("rm")).collect();
            assert_eq!(
                removals,
                [
                    "rm --force a1",
                    "rm --force b2",
                    "rm --force a1",
                    "rm --force a1",
                    "rm --force a1"
                ]
            );
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[tokio::test]
    async fn a_container_that_only_has_a_helpers_label_stays() {
        for runtime in [Runtime::Podman, Runtime::Docker] {
            let helpers = [("a1", "wiki_data"), ("b2", "wiki_data"), ("c3", "wiki_data")];
            let (engine, dir) = engine_with_helpers(runtime, &format!("label-{}", runtime.program()), &helpers);
            std::fs::write(dir.join("named/b2"), "by-hand").unwrap();
            std::fs::write(dir.join("named/c3"), "rizzy-hub-files-ab12cd-web").unwrap();

            engine.remove_helpers(&["wiki_data".into()]).await.unwrap();

            assert_eq!(helpers_left(&dir), ["b2", "c3"]);
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[tokio::test]
    async fn closing_files_leaves_the_hubs_own_work_alone() {
        for runtime in [Runtime::Podman, Runtime::Docker] {
            let helpers = [("a1", "wiki_data"), ("b2", "wiki_data")];
            let (engine, dir) = engine_with_helpers(runtime, &format!("work-{}", runtime.program()), &helpers);
            std::fs::write(dir.join("named/b2"), labels::helper_name(labels::WORK_HELPER)).unwrap();

            engine.close_files(&["wiki_data".into()]).await.unwrap();
            assert_eq!(helpers_left(&dir), ["b2"]);

            engine.remove_helpers(&["wiki_data".into()]).await.unwrap();
            assert!(helpers_left(&dir).is_empty());
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[tokio::test]
    async fn a_helper_that_ends_by_itself_stops_nothing() {
        let helpers = [("a1", "wiki_data"), ("b2", "wiki_data"), ("c3", "shop_data")];
        let (engine, dir) = engine_with_helpers(Runtime::Docker, "ending", &helpers);
        for id in ["a1", "c3"] {
            std::fs::write(dir.join("ending").join(id), "").unwrap();
        }

        engine.remove_helpers(&["wiki_data".into()]).await.unwrap();

        assert_eq!(helpers_left(&dir), ["c3"], "another volume's helper was looked at");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn a_helper_that_stays_is_reported_with_the_engines_reason() {
        let (engine, dir) = engine_with_helpers(Runtime::Podman, "stays", &[("a1", "wiki_data"), ("b2", "wiki_data")]);
        std::fs::write(dir.join("busy/a1"), "99").unwrap();

        let error = engine.remove_helpers(&["wiki_data".into()]).await.unwrap_err();

        assert!(error.to_string().contains("already in progress"), "{error}");
        assert_eq!(helpers_left(&dir), ["a1"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn parses_podman_ps_json() {
        let containers = parse_containers(PS).unwrap();

        assert_eq!(containers.len(), 2);
        assert_eq!(containers[0].name, "grafana");
        assert_eq!(containers[0].image_id, "5f1e");
        assert!(containers[0].is_running());
        assert_eq!(
            containers[0].ports,
            vec!["0.0.0.0:3000->3000/tcp", "10.213.7.1:25565-25567->25565-25567/udp"]
        );
        assert!(containers[1].labels.is_empty());
        assert_eq!((containers[1].exit_code, containers[1].restarts), (2, 4));
        assert_eq!(containers[1].started_at, "1798252112");
    }

    #[test]
    fn labelled_containers_become_services() {
        let containers = parse_containers(PS).unwrap();
        let service = containers[0].service().unwrap();

        assert_eq!(service.name, "Grafana");
        assert_eq!(service.url, "http://grafana.lan");
        assert_eq!(service.status, "running");
        assert!(containers[1].service().is_none());
    }

    #[test]
    fn a_listed_container_is_named_by_how_it_is() {
        let mut container = parse_containers(PS).unwrap().remove(0);
        let mut condition = |state: &str, status: &str, exit_code, restarts| {
            container.state = state.into();
            container.status = status.into();
            (container.exit_code, container.restarts) = (exit_code, restarts);
            container.condition().to_owned()
        };

        assert_eq!(condition("running", "Up 2 hours", 0, 0), "running");
        assert_eq!(condition("running", "Up 2 hours (healthy)", 0, 3), "running");
        assert_eq!(condition("running", "Up 8 seconds (unhealthy)", 0, 0), "unhealthy");
        assert_eq!(condition("running", "Up 8 seconds (starting)", 0, 0), "starting");
        assert_eq!(
            condition("running", "Up 8 seconds (health: starting)", 0, 0),
            "starting"
        );
        // A crash loop, as Podman tells it at different moments.
        assert_eq!(condition("running", "Up Less than a second", 0, 16), "restarting");
        assert_eq!(condition("initialized", "Initialized", 0, 18), "restarting");
        assert_eq!(condition("exited", "Exited (1) 1 second ago", 1, 18), "restarting");
        assert_eq!(condition("exited", "Exited (1) 2 hours ago", 1, 18), "failed");
        assert_eq!(condition("exited", "Exited (143) 2 seconds ago", 143, 1), "exited");
        assert_eq!(condition("stopped", "Stopped", 0, 0), "exited");
        assert_eq!(condition("created", "Created", 0, 0), "created");
    }

    #[test]
    fn parses_docker_inspect_json() {
        let inspected = r#"[
          {"Id":"abc123","Name":"/blog-web","Image":"sha256:9e8d","Config":{"Image":"nginx:1.27","Labels":{"rizzy.name":"Blog, mine"}},
           "State":{"Status":"running"},
           "NetworkSettings":{"Ports":{"80/tcp":[{"HostIp":"10.213.7.2","HostPort":"8080"},{"HostIp":"::","HostPort":"8080"}],
                                       "443/tcp":null}}},
          {"Id":"def456","Name":"/db","Config":{"Image":"postgres","Labels":null},"RestartCount":4,
           "State":{"Status":"restarting","ExitCode":2,"StartedAt":"2026-12-26T03:00:00.1Z"},
           "NetworkSettings":{"Ports":{}}}
        ]"#;
        let statuses = BTreeMap::from([("abc123", "Up 2 hours"), ("def456", "Exited (0) 3 days ago")]);
        let containers = parse_docker_containers(inspected, &statuses).unwrap();

        assert_eq!(containers[0].name, "blog-web");
        assert_eq!(containers[0].image, "nginx:1.27");
        assert_eq!(containers[0].image_id, "9e8d");
        assert!(containers[0].is_running());
        assert_eq!(containers[0].status, "Up 2 hours");
        assert_eq!(containers[0].labels["rizzy.name"], "Blog, mine");
        assert_eq!(containers[0].ports, vec!["10.213.7.2:8080->80/tcp"]);
        assert_eq!(containers[1].state, "restarting");
        assert_eq!((containers[1].exit_code, containers[1].restarts), (2, 4));
        assert_eq!(containers[1].started_at, "2026-12-26T03:00:00.1Z");
        assert!(containers[1].ports.is_empty());
    }

    #[test]
    fn a_deploy_replaced_the_images_its_containers_no_longer_run() {
        let running = |name: &str, image_id: &str| Container {
            id: name.into(),
            name: name.into(),
            image: String::new(),
            image_id: image_id.into(),
            state: "running".into(),
            status: String::new(),
            labels: BTreeMap::new(),
            ports: Vec::new(),
            exit_code: 0,
            restarts: 0,
            started_at: String::new(),
        };
        let before = [
            running("web", "old"),
            running("worker", "old"),
            running("db", "same"),
            running("x", ""),
        ];
        let after = [running("web", "new"), running("worker", "new"), running("db", "same")];

        assert_eq!(replaced_images(&before, &after), ["old"]);
        assert!(replaced_images(&after, &after).is_empty());
        assert!(replaced_images(&[], &after).is_empty());
    }

    #[test]
    fn only_a_small_file_comes_out_of_an_archive() {
        let archive = |kind: tar::EntryType, bytes: &[u8]| {
            let mut builder = tar::Builder::new(Vec::new());
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(kind);
            header.set_size(bytes.len() as u64);
            builder.append_data(&mut header, "icon.png", bytes).unwrap();
            builder.into_inner().unwrap()
        };

        let small = archive(tar::EntryType::Regular, b"icon");
        assert_eq!(only_file(&small, 1024), Ok(b"icon".to_vec()));
        // As much of a large one as is ever read.
        let large = archive(tar::EntryType::Regular, &[7; 9000]);
        assert_eq!(only_file(&large[..2048], 1024), Err("is larger than 1 KB".to_owned()));
        let folder = archive(tar::EntryType::Directory, b"");
        assert_eq!(only_file(&folder, 1024), Err("is not a file".to_owned()));
        assert!(only_file(&small[..514], 1024).is_err());
        assert!(only_file(&[0; 1024], 1024).is_err());
    }

    #[test]
    fn empty_output_means_no_containers() {
        assert!(parse_containers("").unwrap().is_empty());
    }
}
