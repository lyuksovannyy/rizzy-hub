//! Looks at every machine a few times an hour and tells the hub's people when something stops
//! working, and when it works again. Each problem is told once: after two bad looks in a row,
//! so a reboot or a slow minute is no news.

use std::collections::{HashMap, HashSet};

use hub_ops::Runtime;
use hub_ops::host::{self, ContainerSample, Sample, Usage};
use laravel::model::{create, update};
use laravel::task;
use laravel::time::Timestamp;

use crate::config::hub::Hub;
use crate::models::{Certificate, Database, HealthProblem, Server, ServerSample, Service};
use crate::support::notifications::{self, Kind, Message};
use crate::support::{backups, database_backups};

const AT_ONCE: usize = 4;
const BAD_LOOKS: i64 = 2;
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
        Ok::<_, laravel::Error>((server, sample, looked_at))
    })
    .await?;

    for (server, sample, looked_at) in samples {
        // One machine's trouble, such as a row deleted meanwhile, is not the next one's...
        if let Err(error) = record(server, sample, looked_at).await {
            laravel::report(error);
        }
    }
    check_certificates().await?;
    ServerSample::prune().await
}

/// Keeps one look at a machine and tells what changed. No server is the hub's own machine.
pub async fn record(
    server: Option<Server>,
    sample: Result<Sample, String>,
    looked_at: Timestamp,
) -> laravel::Result<()> {
    let id = server.as_ref().map(|server| server.id);
    let before = ServerSample::last_containers(id).await?;
    ServerSample::keep(id, sample.as_ref().ok(), looked_at).await?;

    let row = match server {
        Some(server) => Some(server),
        None => Server::this_machine().await?,
    };
    let mut machine = Machine {
        id,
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

struct Machine {
    /// None for the hub's own, also when it has a row.
    id: Option<u64>,
    looked_at: Timestamp,
    name: String,
    path: String,
    row: Option<Server>,
    problems: Problems,
}

impl Machine {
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
        if matches!(news, Some(News::Broke)) {
            if let Some(row) = &mut self.row {
                update!(row {
                    status: "unreachable",
                    status_detail: Some(why.to_owned()),
                })
                .await?;
            }
            self.tell(
                Kind::Servers,
                "unreachable",
                format!("{} is unreachable", self.name),
                Some(why.to_owned()),
            )
            .await?;
        }

        Ok(())
    }

    async fn answered(&mut self, sample: &Sample, before: &[ContainerSample]) -> laravel::Result<()> {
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

        if let Some(News::Over(since)) = self.problems.look(Kind::Servers, "reachable", Look::Good).await? {
            self.tell(
                Kind::Servers,
                "connected",
                format!("{} answers again", self.name),
                Some(format!("It was unreachable for {}.", ago(since))),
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
        let (status, title) = match self.problems.look(Kind::Disks, "disk", look).await? {
            Some(News::Broke) => ("warn", format!("Disk {}% full on {}", disk.percent(), self.name)),
            Some(News::Over(_)) => ("ok", format!("Disk has room again on {}", self.name)),
            None => return Ok(()),
        };

        self.tell(Kind::Disks, status, title, Some(left)).await
    }

    async fn judge_engine(&mut self, error: Option<&String>) -> laravel::Result<()> {
        let engine = match (&self.id, &self.row) {
            (Some(_), Some(row)) => row.runtime_kind().label(),
            _ => Runtime::Podman.label(),
        };
        let look = if error.is_some() { Look::Bad } else { Look::Good };
        match self.problems.look(Kind::Servers, "engine", look).await? {
            Some(News::Broke) => {
                let title = format!("{engine} doesn't answer on {}", self.name);
                self.tell(Kind::Servers, "failed", title, error.cloned()).await
            }
            Some(News::Over(since)) => {
                let title = format!("{engine} answers again on {}", self.name);
                let body = format!("It didn't for {}.", ago(since));
                self.tell(Kind::Servers, "connected", title, Some(body)).await
            }
            None => Ok(()),
        }
    }

    async fn judge_containers(
        &mut self,
        containers: &[ContainerSample],
        before: &[ContainerSample],
    ) -> laravel::Result<()> {
        let subjects = Subjects::on(self.id).await?;
        let mut seen = HashSet::new();

        for container in containers {
            let earlier = before.iter().find(|earlier| earlier.name == container.name);
            let owner = subjects.owner(container);
            let known = self.problems.has(Kind::Containers, &container.name);
            let (mut look, trouble) = judge(container, earlier);
            if look == Look::Bad {
                look = match owner {
                    Some(owner) => owner.excuse(self.looked_at).await?.unwrap_or(look),
                    // Nobody asked the hub to look after this one, so what lay dead when it first
                    // looked is no news. What was running is.
                    None if known || earlier.is_some_and(ContainerSample::is_running) => look,
                    None => Look::Moot,
                };
            }
            seen.insert(container.name.clone());

            let path = owner.map_or("/containers".into(), Subject::path);
            let (status, title, body) = match self.problems.look(Kind::Containers, &container.name, look).await? {
                Some(News::Broke) => (
                    trouble.status,
                    format!("{} {} on {}", container.name, trouble.says, self.name),
                    trouble.detail,
                ),
                Some(News::Over(since)) => (
                    "running",
                    format!("{} runs again on {}", container.name, self.name),
                    format!("The trouble lasted {}.", ago(since)),
                ),
                None => continue,
            };
            self.tell_at(Kind::Containers, status, title, Some(body), path).await?;
        }

        for subject in subjects.all() {
            let key = missing(subject.container_name());
            let exists = containers.iter().any(|container| subject.owns(container));
            let look = match exists {
                true => Look::Good,
                // One of those the engine told nothing about may be its own.
                false if containers.iter().any(|container| container.uninspected) => Look::Unclear,
                false => subject.excuse(self.looked_at).await?.unwrap_or(Look::Bad),
            };
            seen.insert(key.clone());

            let name = subject.name();
            let (status, title, body) = match self.problems.look(Kind::Containers, &key, look).await? {
                Some(News::Broke) => (
                    "failed",
                    format!("{name} has no containers on {}", self.name),
                    "The hub deployed it, but none of its containers exist any more. Deploy it again.".to_owned(),
                ),
                Some(News::Over(since)) => (
                    "running",
                    format!("{name} has its containers back on {}", self.name),
                    format!("They were gone for {}.", ago(since)),
                ),
                None => continue,
            };
            self.tell_at(Kind::Containers, status, title, Some(body), subject.path())
                .await?;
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

        Ok(Self {
            services: services
                .get()
                .await?
                .into_iter()
                .map(|service| Subject::Service(Box::new(service)))
                .collect(),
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
    /// the hub is working on it, or a deploy failed, which was told already.
    async fn excuse(&self, looked_at: Timestamp) -> laravel::Result<Option<Look>> {
        match self.status() {
            "running" => {}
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

/// How a container looks by itself, whoever it belongs to.
fn judge(container: &ContainerSample, earlier: Option<&ContainerSample>) -> (Look, Trouble) {
    let restarts = earlier
        .filter(|earlier| !earlier.uninspected)
        .map_or(0, |earlier| container.restarts - earlier.restarts);
    let down = |detail: String| (Look::Bad, Trouble::new("failed", "is down", detail));

    if container.uninspected {
        return (Look::Unclear, Trouble::new("unknown", "is unknown", ""));
    }
    if !container.should_run() && !container.unhealthy {
        let look = if container.is_running() { Look::Good } else { Look::Moot };
        return (look, Trouble::new("failed", "is down", ""));
    }
    if restarts >= RESTART_LOOP || container.state == "restarting" {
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
            Some(News::Broke) if days < 0 => (
                "expired",
                format!("The certificate for {of} expired"),
                certificate.error,
            ),
            Some(News::Broke) => (
                "expiring",
                match days {
                    0 => format!("The certificate for {of} expires today"),
                    1 => format!("The certificate for {of} expires tomorrow"),
                    _ => format!("The certificate for {of} expires in {days} days"),
                },
                certificate.error,
            ),
            Some(News::Over(_)) => (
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
    Broke,
    /// Over, after it began then.
    Over(Timestamp),
}

/// What a look changes about a problem that has had this many bad looks, and was told or not.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    Nothing,
    Begin,
    Count,
    Alert,
    Forget,
    Recover,
}

fn next(known: Option<(i64, bool)>, look: Look) -> Step {
    match (look, known) {
        (Look::Bad, None) => Step::Begin,
        (Look::Bad, Some((_, true))) => Step::Nothing,
        (Look::Bad, Some((looks, false))) if looks + 1 >= BAD_LOOKS => Step::Alert,
        (Look::Bad, Some(_)) => Step::Count,
        (Look::Good, Some((_, true))) => Step::Recover,
        (Look::Good | Look::Moot, Some(_)) => Step::Forget,
        _ => Step::Nothing,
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

    /// Notes one look and answers what there is to tell about it, if anything. It is noted
    /// before it is told, so a hub that stops halfway stays silent rather than repeating itself.
    async fn look(&mut self, kind: Kind, subject: &str, look: Look) -> laravel::Result<Option<News>> {
        let key = (kind, subject.to_owned());
        let known = self.open.get(&key).map(|p| (p.bad_samples, p.alerted_at.is_some()));

        match next(known, look) {
            Step::Nothing => {}
            Step::Begin => {
                let problem = create!(HealthProblem {
                    kind,
                    subject,
                    server_id: self.server_id,
                    bad_samples: 1,
                })
                .await?;
                self.open.insert(key, problem);
            }
            step @ (Step::Count | Step::Alert) => {
                if let Some(problem) = self.open.get_mut(&key) {
                    update!(problem { bad_samples += 1 }).await?;
                    if step == Step::Alert {
                        update!(problem {
                            alerted_at: Some(laravel::now().timestamp())
                        })
                        .await?;
                        return Ok(Some(News::Broke));
                    }
                }
            }
            step @ (Step::Forget | Step::Recover) => {
                if let Some(problem) = self.open.remove(&key) {
                    let since = problem.created_at;
                    problem.delete().await?;
                    if step == Step::Recover {
                        return Ok(Some(News::Over(since)));
                    }
                }
            }
        }

        Ok(None)
    }
}

/// How long ago, in the one unit that matters.
fn ago(since: Timestamp) -> String {
    let minutes = (laravel::now().timestamp().as_second() - since.as_second()) / 60;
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
        assert_eq!(next(None, Look::Good), Step::Nothing);
        assert_eq!(next(None, Look::Bad), Step::Begin);
        assert_eq!(next(Some((1, false)), Look::Good), Step::Forget);
        assert_eq!(next(Some((1, false)), Look::Bad), Step::Alert);
        assert_eq!(next(Some((2, true)), Look::Bad), Step::Nothing);
        assert_eq!(next(Some((2, true)), Look::Unclear), Step::Nothing);
        assert_eq!(next(Some((2, true)), Look::Moot), Step::Forget);
        assert_eq!(next(Some((2, true)), Look::Good), Step::Recover);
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
