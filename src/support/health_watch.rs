//! Looks at every machine a few times an hour and tells the hub's people when something stops
//! working, and when it works again. Each problem is told once: after two bad looks in a row,
//! so a reboot or a slow minute is no news. It is over after two good ones, and what comes back
//! within an hour is told once more and then left alone until it holds.

use std::collections::{HashMap, HashSet};

use hub_ops::host::{self, ContainerSample, Sample, Usage};
use hub_ops::{Containers, Runtime};
use laravel::model::{create, update};
use laravel::task;
use laravel::time::Timestamp;

use crate::config::hub::Hub;
use crate::models::{Certificate, Database, HealthProblem, Outpost, S3Destination, Server, ServerSample, Service};
use crate::support::backup_standing::{self, Board, Report, Standing as BackupStanding};
use crate::support::displays::Displays;
use crate::support::notifications::{self, Kind, Message};
use crate::support::s3_checks::Refusal;
use crate::support::{backups, database_backups, machines};

const AT_ONCE: usize = 4;
const BAD_LOOKS: i64 = 2;
const GOOD_LOOKS: i64 = 2;
/// Good looks in a row, an hour of them, after which a problem that came and went is over.
const STEADY_LOOKS: i64 = 12;
/// A disk is too full from the first and has room again below the second, so one that hovers
/// around a limit isn't reported every hour.
const DISK_FULL_PERCENT: i64 = 90;
const DISK_FINE_PERCENT: i64 = 87;
/// The nightly renewal starts 30 days before the end, so by now it failed for two weeks.
const CERTIFICATE_DAYS: i64 = 14;
/// Restarts between two looks that make a container one that can't stay up.
const RESTART_LOOP: i64 = 3;

/// Samples every machine that was set up, and judges what came back. For the scheduler.
pub async fn watch(hub: &Hub) -> laravel::Result<()> {
    // The hub's own machine is looked at from here, whether it has a row or not.
    let mut machines = vec![None];
    let servers = Server::query()
        .filter(Server::local.eq(false))
        .filter(Server::status.ne("new"))
        .get()
        .await?;
    machines.extend(servers.into_iter().map(Some));

    let samples = task::map(machines, AT_ONCE, async |server| {
        let looked_at = laravel::now().timestamp();
        let engine = match &server {
            Some(server) => server.containers(hub),
            None => hub.containers(),
        };
        let sample = host::sample(&engine)
            .await
            .map_err(|error| one_line(&error.to_string()));
        Ok::<_, laravel::Error>((server, engine, sample, looked_at))
    })
    .await?;

    for (server, engine, sample, looked_at) in samples {
        // One machine's trouble, such as a row deleted meanwhile, is not the next one's...
        if let Err(error) = record(server, &engine, sample, looked_at).await {
            laravel::report(error);
        }
    }
    check_certificates().await?;
    check_backups(hub).await?;
    ServerSample::prune().await
}

/// Keeps one look at a machine and tells what changed. No server is the hub's own machine. The
/// engine is only asked for the name of a container there is news about.
pub async fn record(
    server: Option<Server>,
    engine: &Containers,
    mut sample: Result<Sample, String>,
    looked_at: Timestamp,
) -> laravel::Result<()> {
    let id = server.as_ref().map(|server| server.id);
    let before = Before::of(id).await?;
    if let Ok(Sample {
        containers: Ok(containers),
        ..
    }) = &mut sample
    {
        for container in containers {
            container.keeps_restarting = keeps_restarting(container, before.of_container(&container.name));
        }
    }
    ServerSample::keep(id, sample.as_ref().ok(), looked_at).await?;

    let row = match server {
        Some(server) => Some(server),
        None => Server::this_machine().await?,
    };
    let mut machine = Machine {
        id,
        engine,
        looked_at,
        name: row.as_ref().map_or("the hub's machine".into(), |row| row.name.clone()),
        path: row
            .as_ref()
            .map_or("/servers".into(), |row| format!("/servers/{}", row.uuid)),
        problems: Problems::on(id).await?,
        row,
    };

    match sample {
        Ok(sample) => machine.answered(&sample, &before).await,
        Err(why) => machine.kept_silent(&why).await,
    }
}

/// The last look that saw a machine's containers.
#[derive(Default)]
struct Before {
    at: Option<Timestamp>,
    containers: Vec<ContainerSample>,
}

impl Before {
    async fn of(server_id: Option<u64>) -> laravel::Result<Self> {
        let Some(sample) = ServerSample::last_with_containers(server_id).await? else {
            return Ok(Self::default());
        };

        Ok(Self {
            at: Some(sample.created_at),
            containers: sample.containers.map(|containers| containers.0).unwrap_or_default(),
        })
    }

    fn of_container(&self, name: &str) -> Option<&ContainerSample> {
        self.containers.iter().find(|container| container.name == name)
    }
}

struct Machine<'a> {
    /// None for the hub's own, also when it has a row.
    id: Option<u64>,
    engine: &'a Containers,
    looked_at: Timestamp,
    name: String,
    path: String,
    row: Option<Server>,
    problems: Problems,
}

impl Machine<'_> {
    async fn kept_silent(&mut self, why: &str) -> laravel::Result<()> {
        if let Some(row) = &mut self.row {
            update!(row {
                sampled_at: Some(self.looked_at),
                sample_error: Some(why.to_owned()),
            })
            .await?;
        }

        // What runs there and how full it is can't be known now, so those problems stay as they are.
        let news = self.problems.look(Kind::Servers, "reachable", Look::Bad).await?;
        // One good look in between has set the row back without ending the problem.
        if self.problems.is_told(Kind::Servers, "reachable")
            && let Some(row) = &mut self.row
            && row.status != "unreachable"
        {
            update!(row {
                status: "unreachable",
                status_detail: Some(why.to_owned()),
            })
            .await?;
        }
        if let Some(News::Broke { again }) = news {
            let (title, body) = broke(again, format!("{} is unreachable", self.name), Some(why.to_owned()));
            self.tell(Kind::Servers, "unreachable", title, body).await?;
        }

        Ok(())
    }

    async fn answered(&mut self, sample: &Sample, before: &Before) -> laravel::Result<()> {
        if let Some(row) = &mut self.row {
            let (memory, disk) = (sample.memory, sample.disk);
            update!(row {
                sampled_at: Some(self.looked_at),
                sample_error: None::<String>,
                cpu_percent: sample.cpu_percent,
                memory_used_bytes: memory.map(|usage| usage.used_bytes),
                memory_total_bytes: memory.map(|usage| usage.total_bytes),
                disk_used_bytes: disk.map(|usage| usage.used_bytes),
                disk_total_bytes: disk.map(|usage| usage.total_bytes),
            })
            .await?;
            // The hub's own machine is looked at from inside, which says nothing about SSH.
            if self.id.is_some() && row.status == "unreachable" {
                let ready = row.preflight_report().is_some_and(|report| report.is_ready());
                update!(row {
                    status: if ready { "ready" } else { "needs-attention" },
                    status_detail: None::<String>,
                })
                .await?;
            }
        }

        if let Some(News::Over { lasted }) = self.problems.look(Kind::Servers, "reachable", Look::Good).await? {
            self.tell(
                Kind::Servers,
                "connected",
                format!("{} answers again", self.name),
                Some(over("It was unreachable for", lasted)),
            )
            .await?;
        }
        if let Some(disk) = sample.disk {
            self.judge_disk(disk).await?;
        }
        self.judge_engine(sample.containers.as_ref().err()).await?;
        if let Ok(containers) = &sample.containers {
            self.judge_containers(containers, before).await?;
        }

        Ok(())
    }

    async fn judge_disk(&mut self, disk: Usage) -> laravel::Result<()> {
        let look = match disk.percent() {
            percent if percent >= DISK_FULL_PERCENT => Look::Bad,
            percent if percent < DISK_FINE_PERCENT => Look::Good,
            _ => Look::Unclear,
        };
        let left = format!(
            "{} left of {}.",
            backups::human_size((disk.total_bytes - disk.used_bytes).max(0) as u64),
            backups::human_size(disk.total_bytes.max(0) as u64)
        );
        let (status, (title, body)) = match self.problems.look(Kind::Disks, "disk", look).await? {
            Some(News::Broke { again }) => {
                let title = format!("Disk {}% full on {}", disk.percent(), self.name);
                ("warn", broke(again, title, Some(left)))
            }
            Some(News::Over { .. }) => ("ok", (format!("Disk has room again on {}", self.name), Some(left))),
            None => return Ok(()),
        };

        self.tell(Kind::Disks, status, title, body).await
    }

    async fn judge_engine(&mut self, error: Option<&String>) -> laravel::Result<()> {
        let engine = match (&self.id, &self.row) {
            (Some(_), Some(row)) => row.runtime_kind().label(),
            _ => Runtime::Podman.label(),
        };
        let look = if error.is_some() { Look::Bad } else { Look::Good };
        match self.problems.look(Kind::Servers, "engine", look).await? {
            Some(News::Broke { again }) => {
                let title = format!("{engine} doesn't answer on {}", self.name);
                let (title, body) = broke(again, title, error.cloned());
                self.tell(Kind::Servers, "failed", title, body).await
            }
            Some(News::Over { lasted }) => {
                let title = format!("{engine} answers again on {}", self.name);
                let body = over("It didn't for", lasted);
                self.tell(Kind::Servers, "connected", title, Some(body)).await
            }
            None => Ok(()),
        }
    }

    async fn judge_containers(&mut self, containers: &[ContainerSample], before: &Before) -> laravel::Result<()> {
        let subjects = Subjects::on(self.id).await?;
        let mut seen = HashSet::new();

        for container in containers {
            if subjects.outposts.iter().any(|outpost| outpost.owns(container)) {
                continue;
            }
            let earlier = before.of_container(&container.name);
            let owner = subjects.owner(container);
            let known = self.problems.has(Kind::Containers, &container.name);
            let ran = earlier.is_some_and(ContainerSample::is_running);
            let (mut look, trouble) = judge(container, earlier);
            if look == Look::Bad {
                look = match owner {
                    Some(owner) => {
                        let broke_since = self.broke_since(owner, &container.name, ran, before);
                        owner.excuse(self.looked_at, broke_since).await?.unwrap_or(look)
                    }
                    // Nobody asked the hub to look after this one, so what lay dead when it first
                    // looked is no news. What was running is.
                    None if known || ran => look,
                    None => Look::Moot,
                };
            }
            seen.insert(container.name.clone());

            let Some(news) = self.problems.look(Kind::Containers, &container.name, look).await? else {
                continue;
            };
            let path = owner.map_or("/containers".into(), Subject::path);
            // Its raw name is told too: two services may both have a "Web".
            let (called, which) = match self.shown_name(&container.name).await? {
                Some(name) => (name, format!(" The container is {}.", container.name)),
                None => (container.name.clone(), String::new()),
            };
            let (status, (title, body)) = match news {
                News::Broke { again } => {
                    let title = format!("{called} {} on {}", trouble.says, self.name);
                    (
                        trouble.status,
                        broke(again, title, Some(format!("{}{which}", trouble.detail))),
                    )
                }
                News::Over { lasted } => (
                    "running",
                    (
                        format!("{called} runs again on {}", self.name),
                        Some(format!("{}{which}", over("The trouble lasted", lasted))),
                    ),
                ),
            };
            self.tell_at(Kind::Containers, status, title, body, path).await?;
        }

        for subject in subjects.all() {
            self.judge_subject(subject, containers, before, &mut seen).await?;
        }

        // A container that was removed is neither broken nor mended, unless its service is just
        // replacing it.
        for name in self.problems.unseen(Kind::Containers, &seen) {
            let replacing = subjects.all().any(|subject| {
                subject.status() != "running"
                    && subject.status() != "stopped"
                    && name.starts_with(subject.container_name())
            });
            if !replacing {
                self.problems.look(Kind::Containers, &name, Look::Moot).await?;
            }
        }

        Ok(())
    }

    /// What the pages call a container. One the hub did not deploy says so in its labels, which a
    /// look doesn't bring; a machine that doesn't answer leaves it its raw name.
    async fn shown_name(&self, container: &str) -> laravel::Result<Option<String>> {
        let displays = Displays::load().await?;
        let display = match displays.named(container) {
            Some(display) => Some(display),
            None => machines::answer(self.engine.detail(container))
                .await
                .ok()
                .map(|found| displays.of(&found.name, &found.image, &found.labels)),
        };

        Ok(display.and_then(|display| display.name))
    }

    /// A service or database as a whole: whether it has containers, and whether any of them runs.
    async fn judge_subject(
        &mut self,
        subject: &Subject,
        containers: &[ContainerSample],
        before: &Before,
        seen: &mut HashSet<String>,
    ) -> laravel::Result<()> {
        let own: Vec<_> = containers.iter().filter(|container| subject.owns(container)).collect();
        let ran = before
            .containers
            .iter()
            .any(|container| container.is_running() && subject.owns(container));
        let name = subject.name();

        // One of those the engine told nothing about may be its own.
        let untold = containers.iter().any(|container| container.uninspected);

        let key = missing(subject.container_name());
        let look = match own.is_empty() {
            false => Look::Good,
            true if untold => Look::Unclear,
            true => {
                let broke_since = self.broke_since(subject, &key, ran, before);
                subject.excuse(self.looked_at, broke_since).await?.unwrap_or(Look::Bad)
            }
        };
        let news = self.problems.look(Kind::Containers, &key, look).await?;
        seen.insert(key);
        let told = match news {
            Some(News::Broke { again }) => Some((
                "failed",
                broke(
                    again,
                    format!("{name} has no containers on {}", self.name),
                    Some("The hub deployed it, but none of its containers exist any more. Deploy it again.".into()),
                ),
            )),
            Some(News::Over { lasted }) => Some((
                "running",
                (
                    format!("{name} has its containers back on {}", self.name),
                    Some(over("They were gone for", lasted)),
                ),
            )),
            None => None,
        };
        if let Some((status, (title, body))) = told {
            self.tell_at(Kind::Containers, status, title, body, subject.path())
                .await?;
        }

        // One finished job beside a running container is as it should be. Nothing but finished
        // ones is not, though each of them did what its restart policy says.
        let key = idle(subject.container_name());
        let look = if own.iter().any(|container| container.is_running()) {
            Look::Good
        } else if !untold && !own.is_empty() && own.iter().all(|container| judge(container, None).0 == Look::Moot) {
            let broke_since = self.broke_since(subject, &key, ran, before);
            subject.excuse(self.looked_at, broke_since).await?.unwrap_or(Look::Bad)
        } else {
            // It has none, may have one that runs, or has one that should and is told of by itself.
            Look::Unclear
        };
        let news = self.problems.look(Kind::Containers, &key, look).await?;
        seen.insert(key);
        let (status, (title, body)) = match news {
            Some(News::Broke { again }) => {
                let displays = Displays::load().await?;
                let ends: Vec<_> = own
                    .iter()
                    .map(|container| {
                        let part = displays.part(subject.container_name(), &container.name);
                        format!("{part} {}", container.exit_code)
                    })
                    .collect();
                let body = format!(
                    "None of its containers runs, and their restart policy does not start them again. Exit codes: {}.",
                    ends.join(", ")
                );
                (
                    "failed",
                    broke(again, format!("{name} is down on {}", self.name), Some(body)),
                )
            }
            Some(News::Over { lasted }) => (
                "running",
                (
                    format!("{name} runs again on {}", self.name),
                    Some(over("It was down for", lasted)),
                ),
            ),
            None => return Ok(()),
        };

        self.tell_at(Kind::Containers, status, title, body, subject.path())
            .await
    }

    /// Whether this is something that worked after the last change to its service, rather than
    /// what a failed deploy left broken.
    fn broke_since(&self, subject: &Subject, problem: &str, ran: bool, before: &Before) -> bool {
        let changed_at = subject.changed_at();

        (ran && before.at.is_some_and(|at| at >= changed_at))
            || self
                .problems
                .last_bad_look(Kind::Containers, problem)
                .is_some_and(|at| at >= changed_at)
    }

    async fn tell(&self, kind: Kind, status: &'static str, title: String, body: Option<String>) -> laravel::Result<()> {
        self.tell_at(kind, status, title, body, self.path.clone()).await
    }

    async fn tell_at(
        &self,
        kind: Kind,
        status: &'static str,
        title: String,
        body: Option<String>,
        path: String,
    ) -> laravel::Result<()> {
        notifications::send(Message {
            kind,
            status,
            title,
            body,
            path: Some(path),
        })
        .await?;

        Ok(())
    }
}

/// What the hub runs on one machine, and so expects to find there.
struct Subjects {
    services: Vec<Subject>,
    /// `support::outposts` asks these every minute and tells of them itself, once and with what
    /// they guard.
    outposts: Vec<Subject>,
    databases: Vec<Subject>,
}

enum Subject {
    Service(Box<Service>),
    Database(Box<Database>),
}

impl Subjects {
    async fn on(server_id: Option<u64>) -> laravel::Result<Self> {
        let services = match server_id {
            Some(id) => Service::query().filter(Service::server_id.eq(id)),
            None => Service::query().filter(Service::server_id.is_null()),
        };
        let databases = match server_id {
            Some(id) => Database::query().filter(Database::server_id.eq(id)),
            None => Database::query().filter(Database::server_id.is_null()),
        };

        let outposts: HashSet<u64> = Outpost::query().pluck(Outpost::service_id).await?.into_iter().collect();
        let (outposts, services): (Vec<_>, Vec<_>) = services
            .get()
            .await?
            .into_iter()
            .partition(|service| outposts.contains(&service.id));
        let subjects = |services: Vec<Service>| {
            services
                .into_iter()
                .map(|service| Subject::Service(Box::new(service)))
                .collect()
        };

        Ok(Self {
            services: subjects(services),
            outposts: subjects(outposts),
            // One inside a service's Compose file is a container of that service.
            databases: databases
                .filter(Database::service_id.is_null())
                .get()
                .await?
                .into_iter()
                .map(|database| Subject::Database(Box::new(database)))
                .collect(),
        })
    }

    fn all(&self) -> impl Iterator<Item = &Subject> {
        self.services.iter().chain(&self.databases)
    }

    fn owner(&self, container: &ContainerSample) -> Option<&Subject> {
        self.all().find(|subject| subject.owns(container))
    }
}

impl Subject {
    fn owns(&self, container: &ContainerSample) -> bool {
        match self {
            Self::Service(service) => container.stack.as_deref() == Some(&service.app_name),
            Self::Database(database) => container.database.as_deref() == Some(&database.container),
        }
    }

    fn container_name(&self) -> &str {
        match self {
            Self::Service(service) => &service.app_name,
            Self::Database(database) => &database.container,
        }
    }

    fn name(&self) -> &str {
        match self {
            Self::Service(service) => &service.name,
            Self::Database(database) => &database.name,
        }
    }

    fn status(&self) -> &str {
        match self {
            Self::Service(service) => &service.status,
            Self::Database(database) => &database.status,
        }
    }

    fn changed_at(&self) -> Timestamp {
        match self {
            Self::Service(service) => service.updated_at,
            Self::Database(database) => database.updated_at,
        }
    }

    fn path(&self) -> String {
        match self {
            Self::Service(service) => format!("/services/{}", service.uuid),
            Self::Database(database) => format!("/databases/{}", database.uuid),
        }
    }

    /// What to make of a container of it that isn't up, when that is no surprise: it was stopped,
    /// the hub is working on it, or a deploy failed, which was told already. A failed deploy often
    /// leaves the old containers running; one of those that `broke_since` has no excuse.
    async fn excuse(&self, looked_at: Timestamp, broke_since: bool) -> laravel::Result<Option<Look>> {
        match self.status() {
            "running" => {}
            "failed" if broke_since => {}
            "stopped" | "new" => return Ok(Some(Look::Moot)),
            _ => return Ok(Some(Look::Unclear)),
        }
        // A deploy that ended after the look replaced what it saw.
        if self.changed_at() > looked_at {
            return Ok(Some(Look::Unclear));
        }
        let busy = match self {
            Self::Service(service) => backups::busy(service).await?,
            Self::Database(database) => database_backups::busy(database).await?,
        };

        Ok(busy.then_some(Look::Unclear))
    }
}

/// What a service or database without any container is filed under. A container's name can't have a `*`.
pub(crate) fn missing(app_name: &str) -> String {
    format!("{app_name}*")
}

/// What one whose containers have all ended, as their restart policy allows, is filed under.
pub(crate) fn idle(app_name: &str) -> String {
    format!("{app_name}*idle")
}

struct Trouble {
    status: &'static str,
    /// Goes between the container's name and its machine's.
    says: &'static str,
    detail: String,
}

impl Trouble {
    fn new(status: &'static str, says: &'static str, detail: impl Into<String>) -> Self {
        Self {
            status,
            says,
            detail: detail.into(),
        }
    }
}

fn restarts_since(container: &ContainerSample, earlier: Option<&ContainerSample>) -> i64 {
    earlier
        .filter(|earlier| !earlier.uninspected)
        .map_or(0, |earlier| container.restarts - earlier.restarts)
}

/// Docker says so itself; with Podman only the count of restarts tells.
fn keeps_restarting(container: &ContainerSample, earlier: Option<&ContainerSample>) -> bool {
    container.state == "restarting" || restarts_since(container, earlier) >= RESTART_LOOP
}

/// How a container looks by itself, whoever it belongs to.
fn judge(container: &ContainerSample, earlier: Option<&ContainerSample>) -> (Look, Trouble) {
    let restarts = restarts_since(container, earlier);
    let down = |detail: String| (Look::Bad, Trouble::new("failed", "is down", detail));

    if container.uninspected {
        return (Look::Unclear, Trouble::new("unknown", "is unknown", ""));
    }
    let loops = keeps_restarting(container, earlier);
    // One that restarts on failure has no exit code while it runs, so only its restarts tell.
    if !container.should_run() && !container.unhealthy && !(loops && container.is_running()) {
        let look = if container.is_running() { Look::Good } else { Look::Moot };
        return (look, Trouble::new("failed", "is down", ""));
    }
    if loops {
        let detail = match restarts {
            ..=1 => format!("The last exit code is {}.", container.exit_code),
            _ => format!("It started {restarts} times since the last check. Its log says why it ends."),
        };
        return (Look::Bad, Trouble::new("failed", "keeps restarting", detail));
    }

    match container.state.as_str() {
        "running" if container.unhealthy => (
            Look::Bad,
            Trouble::new("unhealthy", "is unhealthy", "It runs, but its health check fails."),
        ),
        "running" => (Look::Good, Trouble::new("running", "runs", "")),
        // On purpose, or about to be something else.
        "paused" | "removing" | "stopping" => (Look::Unclear, Trouble::new("paused", "is paused", "")),
        "created" | "configured" | "initialized" => down("It was created but never started.".into()),
        _ => down(format!(
            "It should run, but it ended with exit code {}.",
            container.exit_code
        )),
    }
}

/// Tells of certificates that end soon because they could not be renewed.
pub async fn check_certificates() -> laravel::Result<()> {
    // They are the hub's, so their problems are kept with its machine's.
    let mut problems = Problems::on(None).await?;
    let mut seen = HashSet::new();
    let now = laravel::now().timestamp();

    for certificate in Certificate::query().get().await? {
        let Some(expires_at) = certificate.expires_at.filter(|_| !certificate.cert_pem.is_empty()) else {
            continue;
        };
        seen.insert(certificate.name.clone());
        let days = (expires_at.as_second() - now.as_second()).div_euclid(24 * 60 * 60);
        let look = if days < CERTIFICATE_DAYS { Look::Bad } else { Look::Good };
        let of = match certificate.domains.as_str() {
            "" => certificate.name.as_str(),
            domains => domains,
        };
        let (status, title, body) = match problems.look(Kind::Certificates, &certificate.name, look).await? {
            Some(News::Broke { .. }) if days < 0 => (
                "expired",
                format!("The certificate for {of} expired"),
                certificate.error,
            ),
            Some(News::Broke { .. }) => (
                "expiring",
                match days {
                    0 => format!("The certificate for {of} expires today"),
                    1 => format!("The certificate for {of} expires tomorrow"),
                    _ => format!("The certificate for {of} expires in {days} days"),
                },
                certificate.error,
            ),
            Some(News::Over { .. }) => (
                "valid",
                format!("The certificate for {of} was renewed"),
                Some(format!("It is valid for another {days} days.")),
            ),
            None => continue,
        };
        notifications::send(Message {
            kind: Kind::Certificates,
            status,
            title,
            body: body.or_else(|| Some("The hub renews it every night, and that did not work.".into())),
            path: Some("/proxies".into()),
        })
        .await?;
    }
    for name in problems.unseen(Kind::Certificates, &seen) {
        problems.look(Kind::Certificates, &name, Look::Moot).await?;
    }

    Ok(())
}

/// What the backups of services and databases are filed under, and the S3 destinations.
const BACKUP_OF: &str = "backup:service:";
const DATABASE_BACKUP: &str = "backup:database:";
const STORAGE: &str = "backup:s3:";
/// The hub's own backup, and the lack of any storage: that is told once, not per service.
const HUB_BACKUP: &str = "backup:hub";
const NO_STORAGE: &str = "backup:storage";

pub(crate) fn storage(destination: &S3Destination) -> String {
    format!("{STORAGE}{}", destination.uuid)
}

/// Tells of backups that should have been made and were not. One that was tried and failed told so
/// itself when it ended.
pub async fn check_backups(hub: &Hub) -> laravel::Result<()> {
    let mut problems = Problems::on(None).await?;
    let mut seen = HashSet::new();
    let mut wanted = false;

    let board = Board::load(&hub.timezone()).await?;
    for service in Service::query().order_by(Service::id.asc()).get().await? {
        if !board.plan(&service).is_some_and(|plan| plan.enabled) {
            continue;
        }
        let report = board.report(&service).await?;
        wanted |= report.standing == BackupStanding::Nowhere;
        let subject = format!("{BACKUP_OF}{}", service.uuid);
        let look = match board.is_busy(&service) {
            true => Look::Unclear,
            false => judge_backups(report.standing),
        };
        let news = problems.look(Kind::Backups, &subject, look).await?;
        seen.insert(subject);
        let path = format!("/services/{}?tab=backups", service.uuid);
        tell_of_backups(news, &service.name, report, path, hub).await?;
    }

    let databases = Database::query()
        .filter(Database::service_id.is_null())
        .filter(Database::backup_schedule.ne("off"))
        .order_by(Database::id.asc())
        .get()
        .await?;
    for database in databases {
        let report = board.judge_database(&database);
        wanted |= report.standing == BackupStanding::Nowhere;
        let subject = format!("{DATABASE_BACKUP}{}", database.uuid);
        let look = match board.is_database_busy(&database) {
            true => Look::Unclear,
            false => judge_backups(report.standing),
        };
        let news = problems.look(Kind::Backups, &subject, look).await?;
        seen.insert(subject);
        let name = format!("The database {}", database.name);
        tell_of_backups(news, &name, report, format!("/databases/{}", database.uuid), hub).await?;
    }

    if let Some(report) = backup_standing::of_hub(hub).await? {
        wanted = true;
        let look = judge_backups(report.standing);
        let news = problems.look(Kind::Backups, HUB_BACKUP, look).await?;
        seen.insert(HUB_BACKUP.to_owned());
        tell_of_backups(news, "The hub", report, "/backups".into(), hub).await?;
    }

    let destinations = S3Destination::query().get().await?;
    let look = match (destinations.is_empty(), wanted) {
        (false, _) => Look::Good,
        (true, true) => Look::Bad,
        (true, false) => Look::Moot,
    };
    let told = match problems.look(Kind::Backups, NO_STORAGE, look).await? {
        Some(News::Broke { again }) => Some((
            "nowhere",
            broke(
                again,
                "Backups are on but have nowhere to go".into(),
                Some("There is no S3 destination, so nothing is backed up. Add one.".into()),
            ),
        )),
        Some(News::Over { lasted }) => Some((
            "ok",
            (
                "Backups have somewhere to go again".into(),
                Some(over("There was no S3 destination for", lasted)),
            ),
        )),
        None => None,
    };
    seen.insert(NO_STORAGE.to_owned());
    if let Some((status, (title, body))) = told {
        tell_backups(status, title, body, "/s3".into()).await?;
    }

    // Removed, or switched off. The destinations' own problems are judged when they are checked.
    seen.extend(destinations.iter().map(storage));
    for subject in problems.unseen(Kind::Backups, &seen) {
        problems.look(Kind::Backups, &subject, Look::Moot).await?;
    }

    Ok(())
}

/// A failed try was told when it ended, and a lack of storage is told once for the whole hub. A
/// partial backup was told too, but it is a backup: what was missed before it is over. One that is
/// only scheduled says nothing new: an alarm stands until there is a backup.
fn judge_backups(standing: BackupStanding) -> Look {
    match standing {
        BackupStanding::Missed | BackupStanding::Stale | BackupStanding::Unreadable => Look::Bad,
        BackupStanding::Protected | BackupStanding::Partial => Look::Good,
        BackupStanding::Failed | BackupStanding::Nowhere | BackupStanding::Scheduled => Look::Unclear,
        BackupStanding::Off | BackupStanding::Idle | BackupStanding::Nothing => Look::Moot,
    }
}

async fn tell_of_backups(
    news: Option<News>,
    name: &str,
    report: Report,
    path: String,
    hub: &Hub,
) -> laravel::Result<()> {
    let tz = hub.timezone();
    let on = |at: Timestamp, form: &str| at.to_zoned_datetime(tz.clone()).strftime(form).to_string();
    let last_good = report.last_good_at.map(|at| on(at, "%-d %b"));
    let (status, (title, body)) = match news {
        Some(News::Broke { again }) => {
            let (status, title, body) = match report.standing {
                BackupStanding::Unreadable => (
                    "unreadable",
                    format!("{name} can't be backed up"),
                    // What a parser quotes may be a password.
                    Some("The hub can't read its Compose file. Its Backups tab says why.".to_owned()),
                ),
                BackupStanding::Stale => (
                    "stale",
                    match &last_good {
                        Some(day) => format!("{name} has no good backup since {day}"),
                        None => format!("{name} has no good backup"),
                    },
                    report.reason,
                ),
                _ => (
                    "missed",
                    match report
                        .missed_from
                        .map(|start| start.to_zoned_datetime(tz.clone()).hour())
                    {
                        Some(6..=17) => format!("{name} missed its last backup"),
                        _ => format!("{name} was not backed up last night"),
                    },
                    report.reason.map(|reason| match &last_good {
                        Some(day) => format!("{reason} The last good backup is from {day}."),
                        None => format!("{reason} There is no good backup yet."),
                    }),
                ),
            };
            (status, broke(again, title, body))
        }
        Some(News::Over { .. }) => (
            "protected",
            (
                format!("{name} is backed up again"),
                report
                    .last_good_at
                    .map(|at| format!("The newest good backup is from {}.", on(at, "%-d %b, %H:%M"))),
            ),
        ),
        None => return Ok(()),
    };

    tell_backups(status, title, body, path).await
}

/// Judges an S3 destination by what a check of it said. The answers come hours apart, so looking
/// at its row every few minutes would count one of them many times.
pub async fn judge_storage(destination: &S3Destination, answer: &Result<(), Refusal>) -> laravel::Result<()> {
    let mut problems = Problems::on(None).await?;
    let look = if answer.is_ok() { Look::Good } else { Look::Bad };
    let news = problems.look(Kind::Backups, &storage(destination), look).await?;
    let name = &destination.name;
    let (status, (title, body)) = match (news, answer) {
        (Some(News::Broke { again }), Err(refusal)) => {
            let title = match refusal.answered {
                true => format!("Backup storage {name} refuses backups"),
                false => format!("Backup storage {name} doesn't answer"),
            };
            ("failed", broke(again, title, Some(refusal.why.clone())))
        }
        (Some(News::Over { lasted }), _) => (
            "ok",
            (
                format!("Backup storage {name} takes backups again"),
                Some(over("It didn't for", lasted)),
            ),
        ),
        _ => return Ok(()),
    };

    tell_backups(status, title, body, "/s3".into()).await
}

async fn tell_backups(status: &'static str, title: String, body: Option<String>, path: String) -> laravel::Result<()> {
    notifications::send(Message {
        kind: Kind::Backups,
        status,
        title,
        body,
        path: Some(path),
    })
    .await?;

    Ok(())
}

/// What one look says about one thing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    Bad,
    Good,
    /// Can't tell now: what was known still stands.
    Unclear,
    /// No longer anybody's concern: whatever was known is dropped without a word.
    Moot,
}

#[derive(Debug, PartialEq, Eq)]
enum News {
    Broke {
        /// It was over less than an hour ago.
        again: bool,
    },
    Over {
        /// How long it took. A problem that came and went has no such length.
        lasted: Option<String>,
    },
}

/// The title and text for something that broke.
fn broke(again: bool, title: String, body: Option<String>) -> (String, Option<String>) {
    const SILENCE: &str = "This comes and goes. The hub says no more about it until it has been fine for an hour.";
    if !again {
        return (title, body);
    }

    let body = body.map_or(SILENCE.to_owned(), |body| format!("{body} {SILENCE}"));
    (format!("{title} again"), Some(body))
}

/// The text for something that is over. `took` is the start of a sentence that ends in a time.
fn over(took: &str, lasted: Option<String>) -> String {
    match lasted {
        Some(lasted) => format!("{took} {lasted}."),
        None => "It came and went before, and has been fine for an hour now.".into(),
    }
}

/// What a look changes about a problem.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    Nothing,
    Begin,
    CountBad,
    Alert,
    CountGood,
    Recover,
    Forget,
}

/// Where a problem stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Standing {
    /// Bad looks that were not told yet.
    bad: i64,
    good: i64,
    told: bool,
    over: bool,
    relapsed: bool,
}

impl From<&HealthProblem> for Standing {
    fn from(problem: &HealthProblem) -> Self {
        Self {
            bad: problem.bad_samples,
            good: problem.good_samples,
            told: problem.alerted_at.is_some(),
            over: problem.ended_at.is_some(),
            relapsed: problem.relapsed,
        }
    }
}

fn next(known: Option<Standing>, look: Look) -> Step {
    let Some(known) = known else {
        return if look == Look::Bad { Step::Begin } else { Step::Nothing };
    };
    let enough = |looks| known.good + 1 >= looks;

    match look {
        Look::Unclear => Step::Nothing,
        Look::Moot => Step::Forget,
        Look::Bad if known.told && known.good == 0 => Step::Nothing,
        Look::Bad if !known.told && known.bad + 1 >= BAD_LOOKS => Step::Alert,
        Look::Bad => Step::CountBad,
        Look::Good if known.over && enough(STEADY_LOOKS) => Step::Forget,
        Look::Good if known.over => Step::CountGood,
        // Never told, so nobody waits to hear that it is over...
        Look::Good if !known.told => Step::Forget,
        Look::Good if enough(if known.relapsed { STEADY_LOOKS } else { GOOD_LOOKS }) => Step::Recover,
        Look::Good => Step::CountGood,
    }
}

/// The open problems of one machine, or those that belong to none.
struct Problems {
    server_id: Option<u64>,
    open: HashMap<(Kind, String), HealthProblem>,
}

impl Problems {
    async fn on(server_id: Option<u64>) -> laravel::Result<Self> {
        let problems = match server_id {
            Some(id) => HealthProblem::query().filter(HealthProblem::server_id.eq(id)),
            None => HealthProblem::query().filter(HealthProblem::server_id.is_null()),
        };
        let open = problems
            .get()
            .await?
            .into_iter()
            .map(|problem| ((problem.kind, problem.subject.clone()), problem))
            .collect();

        Ok(Self { server_id, open })
    }

    fn has(&self, kind: Kind, subject: &str) -> bool {
        self.open.contains_key(&(kind, subject.to_owned()))
    }

    fn unseen(&self, kind: Kind, seen: &HashSet<String>) -> Vec<String> {
        self.open
            .keys()
            .filter(|(of, subject)| *of == kind && !seen.contains(subject))
            .map(|(_, subject)| subject.clone())
            .collect()
    }

    fn is_told(&self, kind: Kind, subject: &str) -> bool {
        self.open
            .get(&(kind, subject.to_owned()))
            .is_some_and(|problem| problem.alerted_at.is_some())
    }

    /// When the last bad look was counted, if none after it was good.
    fn last_bad_look(&self, kind: Kind, subject: &str) -> Option<Timestamp> {
        self.open
            .get(&(kind, subject.to_owned()))
            .filter(|problem| problem.good_samples == 0)
            .map(|problem| problem.updated_at)
    }

    /// Notes one look and answers what there is to tell about it, if anything. It is noted
    /// before it is told, so a hub that stops halfway stays silent rather than repeating itself.
    async fn look(&mut self, kind: Kind, subject: &str, look: Look) -> laravel::Result<Option<News>> {
        let key = (kind, subject.to_owned());
        let step = next(self.open.get(&key).map(Standing::from), look);
        if step == Step::Begin {
            let problem = create!(HealthProblem {
                kind,
                subject,
                server_id: self.server_id,
                bad_samples: 1,
            })
            .await?;
            self.open.insert(key, problem);
            return Ok(None);
        }
        if step == Step::Forget {
            if let Some(problem) = self.open.remove(&key) {
                problem.delete().await?;
            }
            return Ok(None);
        }
        let Some(problem) = self.open.get_mut(&key) else {
            return Ok(None);
        };
        let now = laravel::now().timestamp();

        match step {
            Step::Nothing | Step::Begin | Step::Forget => Ok(None),
            Step::CountBad => {
                update!(problem {
                    bad_samples += 1,
                    good_samples: 0,
                })
                .await?;
                Ok(None)
            }
            Step::CountGood => {
                update!(problem {
                    bad_samples: 0,
                    good_samples += 1,
                })
                .await?;
                Ok(None)
            }
            Step::Alert => {
                let again = problem.ended_at.is_some();
                update!(problem {
                    bad_samples += 1,
                    good_samples: 0,
                    alerted_at: Some(now),
                    ended_at: None::<Timestamp>,
                    relapsed: again,
                })
                .await?;
                Ok(Some(News::Broke { again }))
            }
            Step::Recover if problem.relapsed => {
                if let Some(problem) = self.open.remove(&key) {
                    problem.delete().await?;
                }
                Ok(Some(News::Over { lasted: None }))
            }
            Step::Recover => {
                // It was over at the first good look, which was the last change.
                let lasted = Some(between(problem.created_at, problem.updated_at));
                update!(problem {
                    bad_samples: 0,
                    good_samples += 1,
                    alerted_at: None::<Timestamp>,
                    ended_at: Some(now),
                })
                .await?;
                Ok(Some(News::Over { lasted }))
            }
        }
    }
}

/// How much time passed, in the one unit that matters.
fn between(start: Timestamp, end: Timestamp) -> String {
    let minutes = (end.as_second() - start.as_second()) / 60;
    let (count, unit) = match minutes {
        ..=0 => return "less than a minute".into(),
        1..=119 => (minutes, "minute"),
        120..=2879 => (minutes / 60, "hour"),
        _ => (minutes / (24 * 60), "day"),
    };

    format!("{count} {unit}{}", if count == 1 { "" } else { "s" })
}

fn one_line(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");

    line.chars().take(300).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn container(state: &str, policy: &str) -> ContainerSample {
        ContainerSample {
            name: "wiki-web".into(),
            state: state.into(),
            restart_policy: policy.into(),
            ..ContainerSample::default()
        }
    }

    #[test]
    fn a_problem_is_told_after_the_second_bad_look_and_once_when_it_ends() {
        let once = Standing {
            bad: 1,
            ..Standing::default()
        };
        let told = Standing {
            bad: 2,
            told: true,
            ..Standing::default()
        };

        assert_eq!(next(None, Look::Good), Step::Nothing);
        assert_eq!(next(None, Look::Bad), Step::Begin);
        assert_eq!(next(Some(once), Look::Good), Step::Forget);
        assert_eq!(next(Some(once), Look::Bad), Step::Alert);
        assert_eq!(next(Some(told), Look::Bad), Step::Nothing);
        assert_eq!(next(Some(told), Look::Unclear), Step::Nothing);
        assert_eq!(next(Some(told), Look::Moot), Step::Forget);
        assert_eq!(next(Some(told), Look::Good), Step::CountGood);
        assert_eq!(next(Some(Standing { good: 1, ..told }), Look::Good), Step::Recover);
        assert_eq!(next(Some(Standing { good: 1, ..told }), Look::Bad), Step::CountBad);
    }

    #[test]
    fn what_came_back_is_over_after_an_hour_of_good_looks() {
        let over = Standing {
            good: 2,
            over: true,
            ..Standing::default()
        };
        assert_eq!(next(Some(over), Look::Good), Step::CountGood);
        assert_eq!(next(Some(Standing { good: 11, ..over }), Look::Good), Step::Forget);
        assert_eq!(next(Some(over), Look::Bad), Step::CountBad);
        assert_eq!(next(Some(Standing { bad: 1, ..over }), Look::Bad), Step::Alert);

        let relapsed = Standing {
            good: 2,
            told: true,
            relapsed: true,
            ..Standing::default()
        };
        assert_eq!(next(Some(relapsed), Look::Good), Step::CountGood);
        assert_eq!(next(Some(Standing { good: 11, ..relapsed }), Look::Good), Step::Recover);
    }

    #[test]
    fn a_container_is_judged_by_what_it_was_told_to_do() {
        let look = |container: ContainerSample| judge(&container, None).0;

        assert_eq!(look(container("running", "always")), Look::Good);
        assert_eq!(look(container("exited", "always")), Look::Bad);
        assert_eq!(look(container("created", "unless-stopped")), Look::Bad);
        assert_eq!(look(container("exited", "no")), Look::Moot);
        assert_eq!(look(container("exited", "on-failure")), Look::Moot);
        assert_eq!(look(container("paused", "always")), Look::Unclear);
        assert_eq!(look(container("restarting", "always")), Look::Bad);
        let sick = ContainerSample {
            unhealthy: true,
            ..container("running", "always")
        };
        assert_eq!(judge(&sick, None).1.status, "unhealthy");
    }

    #[test]
    fn a_container_that_restarts_over_and_over_is_down_though_it_runs() {
        let with = |restarts| ContainerSample {
            restarts,
            ..container("running", "always")
        };

        assert_eq!(judge(&with(9), Some(&with(8))).0, Look::Good);
        assert_eq!(judge(&with(9), Some(&with(2))).0, Look::Bad);
        // Podman gives no exit code while it runs, so its policy alone doesn't tell that it should.
        let on_failure = |restarts| ContainerSample {
            restart_policy: "on-failure".into(),
            ..with(restarts)
        };
        assert_eq!(judge(&on_failure(9), Some(&on_failure(2))).0, Look::Bad);
        // Replaced by a new one, which counts from zero.
        assert_eq!(judge(&with(0), Some(&with(9))).0, Look::Good);
        // Its restarts weren't told the last time, so they aren't all new.
        let untold = ContainerSample {
            uninspected: true,
            ..with(0)
        };
        assert_eq!(judge(&with(9), Some(&untold)).0, Look::Good);
    }
}
