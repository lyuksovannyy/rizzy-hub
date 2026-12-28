//! How well a service, a database or the hub itself is backed up, in one word and why. Computed whenever somebody asks, never
//! stored: `standing` holds the rules and knows no database, `Board` gathers what it judges by.
//! Its page, the list on `/backups`, the services of a project and the notifications all ask here.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use hub_ops::VolumeKind;
use laravel::db::{self, col};
use laravel::model::update;
use laravel::time::tz::TimeZone;
use laravel::time::{Timestamp, ToSpan, ZonedDateTime};
use serde::Serialize;

use crate::config::backups::WINDOW_HOURS;
use crate::config::hub::Hub;
use crate::models::{
    Backup, Database, DatabaseBackup, HubBackup, Project, RecoveryKey, S3Destination, Server, ServerSample, Service,
};
use crate::support::backup_identity::Running;
use crate::support::backup_plans::{self, Plan, Settings, plan_of};
use crate::support::operations::{failure, reason};
use crate::support::{backups, databases, nightly, s3};

const DEPLOY_FAILED: &str = "Its last deploy failed, so the hub doesn't back it up. Deploy it again.";
const DATABASE_FAILED: &str =
    "Its last deploy or restore failed, so the hub doesn't back it up. Deploy or restore it again.";

/// One of `ui/Status`'s words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    /// Nobody asked for backups.
    Off,
    /// Nothing of it runs, so nothing is due.
    Idle,
    /// No volume of its own.
    Nothing,
    /// There is no storage.
    Nowhere,
    /// The hub can't read the Compose file, so it doesn't know what to copy.
    Unreadable,
    /// Its first night is still to come.
    Scheduled,
    /// The newest good one is too old, or there never was one.
    Stale,
    /// The newest try failed.
    Failed,
    /// The last night passed without a try.
    Missed,
    /// The newest good one lacks a copy or something else.
    Partial,
    Protected,
}

impl Standing {
    /// Whether somebody has to do something about it.
    pub fn needs_attention(self) -> bool {
        matches!(
            self,
            Self::Nowhere | Self::Unreadable | Self::Stale | Self::Failed | Self::Missed | Self::Partial
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    pub standing: Standing,
    /// How much of it: "2 of 3 copies".
    pub detail: Option<String>,
    pub reason: Option<String>,
    /// The newest good one that a storage still has.
    pub last_good_at: Option<Timestamp>,
    pub last_attempt_at: Option<Timestamp>,
    /// When the next one may start. None when none is coming.
    pub next_at: Option<Timestamp>,
    /// When the window that passed without a try opened.
    #[serde(skip)]
    pub missed_from: Option<Timestamp>,
    /// What to know besides, one sentence each.
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Also while an operation has it.
    Runs,
    /// Its last deploy failed, as the words say, and containers of it run all the same.
    FailedButUp(&'static str),
    Idle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Contents {
    Volumes,
    Nothing,
    /// Why the Compose file can't be read.
    Unreadable(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attempt {
    pub at: Timestamp,
    pub outcome: Outcome,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    UnderWay,
    Failed(Option<String>),
    Good,
    Partial {
        detail: String,
        reason: Option<String>,
    },
    /// It worked, and every storage that had it was removed.
    Gone,
}

impl Attempt {
    fn is_good(&self) -> bool {
        matches!(self.outcome, Outcome::Good | Outcome::Partial { .. })
    }
}

/// What `standing` judges by.
#[derive(Debug, Clone)]
pub struct Facts {
    pub state: State,
    /// Since when there is one. None without any.
    pub storage_since: Option<Timestamp>,
    pub contents: Contents,
    /// Since when it runs without a break. None when it doesn't yet.
    pub up_since: Option<Timestamp>,
    /// The newest first, without uploads.
    pub attempts: Vec<Attempt>,
    /// A nightly backup is being made, so those that wait behind it haven't been missed.
    pub night_goes_on: bool,
    pub notes: Vec<String>,
}

/// The first that applies, from top to bottom. A window from before the service ran, was switched on
/// with this schedule and had a storage never counts: one that was stopped for a month isn't too old
/// the day it comes back, and an hour that was changed since was not missed.
pub fn standing(plan: &Plan, facts: &Facts, now: &ZonedDateTime, tz: &TimeZone) -> Report {
    let last_good = facts.attempts.iter().find(|attempt| attempt.is_good());
    let mut report = Report {
        standing: Standing::Off,
        detail: None,
        reason: None,
        last_good_at: last_good.map(|attempt| attempt.at),
        last_attempt_at: facts.attempts.first().map(|attempt| attempt.at),
        next_at: None,
        missed_from: None,
        notes: Vec::new(),
    };
    if !plan.enabled {
        return report;
    }
    report.standing = Standing::Idle;
    if facts.state == State::Idle {
        return report;
    }
    // Before the storage: a service without data needs none.
    match &facts.contents {
        Contents::Nothing => {
            report.standing = Standing::Nothing;
            report.reason = Some("Its Compose file declares no named volumes.".into());
            report.notes = facts.notes.clone();
            return report;
        }
        _ if facts.storage_since.is_none() => {
            report.standing = Standing::Nowhere;
            report.reason = Some("Backups need an S3 destination, and there is none.".into());
            return report;
        }
        Contents::Unreadable(why) => {
            report.standing = Standing::Unreadable;
            report.reason = Some(format!("The hub can't read its Compose file: {why}"));
            return report;
        }
        Contents::Volumes => report.notes = facts.notes.clone(),
    }

    let schedule = Schedule {
        settings: &plan.settings,
        now,
        tz,
    };
    let last_try = facts.attempts.iter().find(|try_| try_.outcome != Outcome::UnderWay);
    let failed = last_try.and_then(|attempt| match &attempt.outcome {
        Outcome::Failed(why) => Some(match why {
            Some(why) => format!("The last try failed: {why}"),
            None => "The last try failed. Its log says why.".into(),
        }),
        _ => None,
    });
    let deploy_failed = match facts.state {
        State::FailedButUp(why) => Some(why.to_owned()),
        _ => None,
    };
    if deploy_failed.is_none() {
        report.next_at = schedule.next(report.last_attempt_at);
    }

    let since = facts
        .up_since
        .map(|up| up.max(plan.since.unwrap_or(up)).max(facts.storage_since.unwrap_or(up)));
    let interval = schedule.interval_hours();
    let is_made =
        |window: &Range<Timestamp>| last_good.is_some_and(|good| good.at >= window.start - (interval - 24).hours());
    let closed = schedule
        .last_closed(facts.night_goes_on)
        .filter(|window| since.is_some_and(|since| window.start >= since) || is_made(window));
    let Some(window) = closed else {
        report.standing = Standing::Scheduled;
        report.reason = deploy_failed.or(failed);
        // Nothing has to be done about it, so it is no reason.
        if report.reason.is_none()
            && let Some(since) = last_good.and(since)
        {
            report.notes.insert(0, starts_afresh(plan, facts, since).to_owned());
        }
        return report;
    };

    let two_closed = since.is_some_and(|since| window.start - interval.hours() >= since);
    let too_old = now.timestamp() - (2 * interval + WINDOW_HOURS).hours();
    let missed = report
        .last_attempt_at
        .is_none_or(|at| at < window.start - (interval - 24).hours());
    report.missed_from = missed.then_some(window.start);
    let not_started = || {
        let clock = |at: Timestamp| at.to_zoned_datetime(tz.clone()).strftime("%H:%M").to_string();
        format!(
            "None started between {} and {}. The hub was off or busy.",
            clock(window.start),
            clock(window.end)
        )
    };

    (report.standing, report.reason) = if two_closed && last_good.is_none_or(|good| good.at < too_old) {
        let why = failed.or_else(|| missed.then(not_started));
        (Standing::Stale, deploy_failed.or(why))
    } else if failed.is_some() {
        (Standing::Failed, deploy_failed.or(failed))
    } else if missed {
        (Standing::Missed, deploy_failed.or_else(|| Some(not_started())))
    } else {
        match last_good.map(|good| &good.outcome) {
            Some(Outcome::Partial { detail, reason }) => {
                report.detail = Some(detail.clone());
                (Standing::Partial, deploy_failed.or_else(|| reason.clone()))
            }
            Some(_) => (Standing::Protected, deploy_failed),
            // One is being made, or the storage that had it is gone.
            None => (Standing::Scheduled, deploy_failed),
        }
    };

    report
}

/// Why the nights before `since` don't count, for one that has backups from then.
fn starts_afresh(plan: &Plan, facts: &Facts, since: Timestamp) -> &'static str {
    if plan.since == Some(since) {
        "Its schedule is new. The nights before it don't count."
    } else if facts.storage_since == Some(since) {
        "The storage is new. The nights before it don't count."
    } else {
        "It was not running for a while. The nights before it came back don't count."
    }
}

struct Schedule<'a> {
    settings: &'a Settings,
    now: &'a ZonedDateTime,
    tz: &'a TimeZone,
}

impl Schedule<'_> {
    fn interval_hours(&self) -> i64 {
        backups::interval_hours(&self.settings.schedule).unwrap_or(24)
    }

    /// The window that opened last before `at`.
    fn window(&self, at: Timestamp) -> Option<Range<Timestamp>> {
        nightly::window(self.settings.hour, &at.to_zoned_datetime(self.tz.clone()), self.tz)
    }

    /// The last window that is over. The night isn't while it goes on: the services take turns,
    /// and the last one may start hours after its window.
    fn last_closed(&self, night_goes_on: bool) -> Option<Range<Timestamp>> {
        let now = self.now.timestamp();
        let window = self.window(now)?;
        let still_on = night_goes_on && now < window.end + 12.hours();
        if window.end <= now && !still_on {
            return Some(window);
        }

        self.window(window.start - 1.seconds())
    }

    /// When the next backup may start, now included, by the rule of `backups::is_due`.
    fn next(&self, last: Option<Timestamp>) -> Option<Timestamp> {
        let now = self.now.timestamp();
        let mut window = self.window(now)?;
        for _ in 0..=8 {
            let since = window.start - (self.interval_hours() - 24).hours();
            if window.end > now && last.is_none_or(|last| last < since) {
                return Some(window.start.max(now));
            }
            // The night after, whose day may have 25 hours.
            window = self.window(window.start + 25.hours())?;
        }

        None
    }
}

/// What the verdicts of everything, or of one service or database, are made from.
pub struct Board {
    tz: TimeZone,
    now: ZonedDateTime,
    projects: HashMap<u64, Project>,
    servers: HashMap<u64, Server>,
    destinations: Vec<S3Destination>,
    /// By service, the newest first.
    attempts: HashMap<u64, Vec<Made>>,
    /// By database that the hub runs, the newest first.
    dumps: HashMap<u64, Vec<Made>>,
    /// By service, the oldest first.
    operations: HashMap<u64, Vec<Operation>>,
    /// Services and databases by machine and name that had a container up in the last look.
    up: HashSet<(Option<u64>, String)>,
    night_goes_on: bool,
}

#[derive(db::FromRow)]
struct BackupLine {
    id: u64,
    service_id: u64,
    status: String,
    left: Option<String>,
    failure: Option<String>,
    created_at: Timestamp,
}

#[derive(db::FromRow)]
struct CopyLine {
    backup_id: u64,
    s3_destination_id: u64,
    status: String,
    detail: Option<String>,
}

/// A backup that is one file: a database's, or the hub's own.
#[derive(db::FromRow)]
struct DumpLine {
    owner: u64,
    status: String,
    stored_on: Option<String>,
    missed: Option<String>,
    failure: Option<String>,
    created_at: Timestamp,
}

struct Made {
    attempt: Attempt,
    /// The storages that have it.
    held_by: Vec<u64>,
}

#[derive(Debug, Clone, db::FromRow)]
struct Operation {
    service_id: u64,
    action: String,
    status: String,
    changed: Option<bool>,
    finished_at: Option<Timestamp>,
}

impl Board {
    pub async fn load(tz: &TimeZone) -> laravel::Result<Self> {
        Self::gather(tz, None, None).await
    }

    pub async fn of(service: &Service, tz: &TimeZone) -> laravel::Result<Self> {
        Self::gather(tz, Some(service.id), Some(0)).await
    }

    pub async fn of_database(database: &Database, tz: &TimeZone) -> laravel::Result<Self> {
        Self::gather(tz, Some(0), Some(database.id)).await
    }

    /// Of every one, or of the `service` and the `database` with these ids. 0 is nobody's.
    async fn gather(tz: &TimeZone, service: Option<u64>, database: Option<u64>) -> laravel::Result<Self> {
        let destinations = S3Destination::by_priority().await?;

        Ok(Self {
            tz: tz.clone(),
            now: laravel::now(),
            projects: by_id(Project::query().get().await?, |project| project.id),
            servers: by_id(Server::query().get().await?, |server| server.id),
            attempts: attempts(service, &destinations).await?,
            dumps: dumps("database_backups", "database_id", database, &destinations).await?,
            operations: operations(service).await?,
            up: what_is_up().await?,
            night_goes_on: night_goes_on().await?,
            destinations,
        })
    }

    pub fn plan(&self, service: &Service) -> Option<Plan> {
        Some(plan_of(service, self.projects.get(&service.project_id)?))
    }

    /// Whether the hub is doing something to it, so its verdict may be another one in a moment.
    pub fn is_busy(&self, service: &Service) -> bool {
        self.is_backing_up(service)
            || self.operations.get(&service.id).is_some_and(|operations| {
                operations
                    .iter()
                    .any(|operation| matches!(operation.status.as_str(), "waiting" | "queued" | "running"))
            })
    }

    /// How many good backups it has that a storage still holds.
    pub fn good(&self, service: &Service) -> usize {
        good(self.attempts.get(&service.id))
    }

    pub fn is_backing_up(&self, service: &Service) -> bool {
        is_under_way(self.attempts.get(&service.id))
    }

    pub async fn report(&self, service: &Service) -> laravel::Result<Report> {
        Ok(self.judge(service, &Running::of(service).await?))
    }

    pub fn judge(&self, service: &Service, running: &Result<Running, String>) -> Report {
        let plan = self.plan(service).unwrap_or_else(|| Plan {
            enabled: false,
            inherits: false,
            settings: Settings::own(service),
            since: None,
        });
        let made = self.attempts.get(&service.id).map(Vec::as_slice).unwrap_or_default();
        let attempts: Vec<_> = made.iter().map(|made| made.attempt.clone()).collect();
        let runs = !matches!(service.status.as_str(), "new" | "stopped" | "failed");
        let facts = Facts {
            state: match service.status.as_str() {
                _ if service.is_blank() => State::Idle,
                "failed" if self.up.contains(&(service.server_id, service.app_name.clone())) => {
                    State::FailedButUp(DEPLOY_FAILED)
                }
                _ if runs => State::Runs,
                _ => State::Idle,
            },
            storage_since: storage_since(&self.destinations),
            contents: match running {
                Ok(running) if running.stack.backed_up_volumes().is_empty() => Contents::Nothing,
                Ok(_) => Contents::Volumes,
                Err(why) => Contents::Unreadable(why.clone()),
            },
            up_since: up_since(
                self.operations.get(&service.id).map(Vec::as_slice).unwrap_or_default(),
                service,
            ),
            notes: self.notes(service, running.as_ref().ok(), made),
            attempts,
            night_goes_on: self.night_goes_on,
        };

        standing(&plan, &facts, &self.now, &self.tz)
    }

    /// The verdict on a database the hub runs on its own. One of a Compose file is part of its service.
    pub fn judge_database(&self, database: &Database) -> Report {
        let made = self.dumps.get(&database.id).map(Vec::as_slice).unwrap_or_default();
        let is_up = || self.up.contains(&(database.server_id, database.container.clone()));
        let facts = Facts {
            state: match database.status.as_str() {
                "new" | "stopped" => State::Idle,
                "failed" if is_up() => State::FailedButUp(DATABASE_FAILED),
                "failed" => State::Idle,
                _ => State::Runs,
            },
            storage_since: storage_since(&self.destinations),
            contents: Contents::Volumes,
            up_since: Some(database.running_since.unwrap_or(database.created_at)),
            attempts: made.iter().map(|made| made.attempt.clone()).collect(),
            night_goes_on: self.night_goes_on,
            notes: self.notes_on_places(database.server_id, "the database", made),
        };

        standing(&plan_of_database(database), &facts, &self.now, &self.tz)
    }

    pub fn is_dumping(&self, database: &Database) -> bool {
        is_under_way(self.dumps.get(&database.id))
    }

    pub fn is_database_busy(&self, database: &Database) -> bool {
        self.is_dumping(database) || databases::is_busy(database)
    }

    pub fn good_dumps(&self, database: &Database) -> usize {
        good(self.dumps.get(&database.id))
    }

    /// What there is to say about the machines the copies are on.
    fn notes_on_places(&self, server_id: Option<u64>, what: &str, made: &[Made]) -> Vec<String> {
        let mut notes = Vec::new();
        let server = server_id.and_then(|id| self.servers.get(&id));
        let held_by = made
            .iter()
            .find(|made| made.attempt.is_good())
            .map(|made| made.held_by.as_slice())
            .unwrap_or_default();
        let holders: Vec<_> = self
            .destinations
            .iter()
            .filter(|destination| held_by.is_empty() || held_by.contains(&destination.id))
            .collect();
        if !holders.is_empty() && holders.iter().all(|destination| destination.is_on(server)) {
            let machine = server.map_or("the hub's own machine", |server| &server.name);
            notes.push(format!(
                "Every copy is on {machine}, like {what} itself: if that machine is lost, so are the backups. Add a destination elsewhere."
            ));
        } else if let [only] = self.destinations.as_slice() {
            notes.push(format!(
                "{} is the only destination: if it is lost, so are the backups. A second one gets a copy automatically.",
                only.name
            ));
        }

        notes
    }

    fn notes(&self, service: &Service, running: Option<&Running>, made: &[Made]) -> Vec<String> {
        let mut notes = self.notes_on_places(service.server_id, "the service", made);
        if let Some(running) = running {
            let left_out = |kind: VolumeKind| {
                let mut sources: Vec<&str> = Vec::new();
                for volume in &running.stack.volumes {
                    if volume.kind == kind && holds_data(&volume.source) && !sources.contains(&volume.source.as_str()) {
                        sources.push(&volume.source);
                    }
                }
                sources.join(", ")
            };
            let (paths, external) = (left_out(VolumeKind::Bind), left_out(VolumeKind::External));
            if !paths.is_empty() {
                notes.push(format!("Host paths are not in its backups: {paths}."));
            }
            if !external.is_empty() {
                notes.push(format!("External volumes are not in its backups: {external}."));
            }
        }

        notes
    }
}

fn storage_since(destinations: &[S3Destination]) -> Option<Timestamp> {
    destinations.iter().map(|destination| destination.created_at).min()
}

fn good(made: Option<&Vec<Made>>) -> usize {
    made.map_or(0, |made| made.iter().filter(|made| made.attempt.is_good()).count())
}

fn is_under_way(made: Option<&Vec<Made>>) -> bool {
    made.is_some_and(|made| made.iter().any(|made| made.attempt.outcome == Outcome::UnderWay))
}

/// A database has a schedule of its own, `off` included.
pub fn plan_of_database(database: &Database) -> Plan {
    Plan {
        enabled: database.backup_schedule != "off",
        inherits: false,
        settings: Settings {
            schedule: database.backup_schedule.clone(),
            hour: database.backup_hour,
            keep: database.backup_keep,
        },
        since: database.backup_planned_at,
    }
}

/// Not a socket, a device or the machine's clock, which nobody expects in a backup.
fn holds_data(path: &str) -> bool {
    let system = ["/dev", "/proc", "/sys", "/run", "/var/run"];

    !path.ends_with(".sock")
        && !["/etc/localtime", "/etc/timezone"].contains(&path)
        && !system.iter().any(|folder| {
            path.strip_prefix(folder)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
}

fn by_id<T>(rows: Vec<T>, id: impl Fn(&T) -> u64) -> HashMap<u64, T> {
    rows.into_iter().map(|row| (id(&row), row)).collect()
}

async fn attempts(only: Option<u64>, destinations: &[S3Destination]) -> laravel::Result<HashMap<u64, Vec<Made>>> {
    let lines: Vec<BackupLine> = db::table("backups")
        .select(["id", "service_id", "status", "left", "created_at"])
        .add_select([failure("backups").alias("failure")])
        .filter(col("trigger").ne("upload"))
        .when_some(only, |query, service| query.filter(col("service_id").eq(service)))
        .order_by(col("id").desc())
        .get()
        .await?;
    let copies: Vec<CopyLine> = db::table("backup_copies")
        .select(["backup_id", "s3_destination_id", "status", "detail"])
        .when_some(only, |query, service| {
            let own = db::table("backups")
                .select(["id"])
                .filter(col("service_id").eq(service));
            query.filter(col("backup_id").is_in(own))
        })
        .order_by("id")
        .get()
        .await?;
    let mut of_backup: HashMap<u64, Vec<CopyLine>> = HashMap::new();
    for copy in copies {
        of_backup.entry(copy.backup_id).or_default().push(copy);
    }

    let mut attempts: HashMap<u64, Vec<Made>> = HashMap::new();
    for line in lines {
        let copies = of_backup.remove(&line.id).unwrap_or_default();
        attempts.entry(line.service_id).or_default().push(Made {
            attempt: Attempt {
                at: line.created_at,
                outcome: outcome(&line, &copies, destinations),
            },
            held_by: copies
                .iter()
                .filter(|copy| copy.status == "succeeded")
                .map(|copy| copy.s3_destination_id)
                .collect(),
        });
    }

    Ok(attempts)
}

fn outcome(line: &BackupLine, copies: &[CopyLine], destinations: &[S3Destination]) -> Outcome {
    match line.status.as_str() {
        "succeeded" => {}
        "failed" => return Outcome::Failed(reason(line.failure.as_deref())),
        _ => return Outcome::UnderWay,
    }
    let held = copies.iter().filter(|copy| copy.status == "succeeded").count();
    let left: Vec<_> = line
        .left
        .as_deref()
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.is_empty())
        .collect();
    if held == 0 {
        return Outcome::Gone;
    }
    let mut reasons: Vec<String> = copies
        .iter()
        .filter(|copy| copy.status != "succeeded")
        .map(|copy| {
            let name = destinations
                .iter()
                .find(|destination| destination.id == copy.s3_destination_id)
                .map_or("a destination", |destination| &destination.name);
            match &copy.detail {
                Some(detail) => format!("{name}: {}.", s3::in_short(detail)),
                None => format!("{name} has no copy."),
            }
        })
        .collect();
    reasons.extend(left.iter().map(|left| format!("{}.", left.trim_end_matches('.'))));

    match (held < copies.len(), left.len()) {
        (false, 0) => Outcome::Good,
        (true, _) => Outcome::Partial {
            detail: format!("{held} of {} copies", copies.len()),
            reason: Some(reasons.join("\n")),
        },
        (false, down) => Outcome::Partial {
            detail: format!("{down} not started again"),
            reason: Some(reasons.join("\n")),
        },
    }
}

/// The backups in `table` by the row in `owner` they are of, the newest first.
async fn dumps(
    table: &'static str,
    owner: &'static str,
    only: Option<u64>,
    destinations: &[S3Destination],
) -> laravel::Result<HashMap<u64, Vec<Made>>> {
    let lines: Vec<DumpLine> = db::table(table)
        .select(["status", "stored_on", "missed", "created_at"])
        .add_select([col(owner).alias("owner")])
        .add_select([failure(table).alias("failure")])
        .when_some(only, |query, id| query.filter(col(owner).eq(id)))
        .order_by(col("id").desc())
        .get()
        .await?;
    let mut dumps: HashMap<u64, Vec<Made>> = HashMap::new();
    for line in lines {
        dumps.entry(line.owner).or_default().push(dump(&line, destinations));
    }

    Ok(dumps)
}

/// These name the storages they are on, so one that was removed since has to be left out here.
fn dump(line: &DumpLine, destinations: &[S3Destination]) -> Made {
    let lines = |text: &Option<String>| -> Vec<String> {
        text.iter().flat_map(|text| text.lines()).map(str::to_owned).collect()
    };
    let on = lines(&line.stored_on);
    let held_by: Vec<u64> = destinations
        .iter()
        .filter(|destination| on.contains(&destination.name))
        .map(|destination| destination.id)
        .collect();
    let missed: Vec<String> = lines(&line.missed)
        .into_iter()
        .filter(|why| {
            destinations
                .iter()
                .any(|destination| backups::is_no_copy_on(&destination.name, why))
        })
        .collect();
    let outcome = match line.status.as_str() {
        "succeeded" if held_by.is_empty() => Outcome::Gone,
        "succeeded" if missed.is_empty() => Outcome::Good,
        "succeeded" => Outcome::Partial {
            detail: format!("{} of {} copies", held_by.len(), held_by.len() + missed.len()),
            reason: Some(missed.join("; ")),
        },
        "failed" => Outcome::Failed(reason(line.failure.as_deref())),
        _ => Outcome::UnderWay,
    };

    Made {
        attempt: Attempt {
            at: line.created_at,
            outcome,
        },
        held_by,
    }
}

async fn operations(only: Option<u64>) -> laravel::Result<HashMap<u64, Vec<Operation>>> {
    let rows: Vec<Operation> = db::table("deployments")
        .select(["service_id", "action", "status", "changed", "finished_at"])
        .when_some(only, |query, service| query.filter(col("service_id").eq(service)))
        .order_by("id")
        .get()
        .await?;
    let mut operations: HashMap<u64, Vec<Operation>> = HashMap::new();
    for row in rows {
        operations.entry(row.service_id).or_default().push(row);
    }

    Ok(operations)
}

/// Since the first good deploy after the last Stop or restore, or after a deploy that failed and
/// left it down: nothing was due until then. The hub keeps few deploys, so a service that is
/// deployed often has the moment on its row.
fn up_since(operations: &[Operation], service: &Service) -> Option<Timestamp> {
    let worked = |operation: &Operation| operation.status == "succeeded";
    let is_good_deploy = |operation: &Operation| worked(operation) && operation.action == "deploy";
    let ended_it = |operation: &Operation| match operation.action.as_str() {
        "stop" | "restore" => worked(operation),
        "deploy" => operation.status == "failed" && operation.changed == Some(true),
        _ => false,
    };
    // A failed deploy counts once a good one followed. Until then its failure is the reason.
    let last_good = operations.iter().rposition(is_good_deploy).unwrap_or_default();
    let ended = operations
        .iter()
        .enumerate()
        .rposition(|(place, operation)| ended_it(operation) && (operation.action != "deploy" || place < last_good));
    let first = operations[ended.map_or(0, |place| place + 1)..]
        .iter()
        .find(|operation| is_good_deploy(operation))
        .and_then(|deploy| deploy.finished_at);

    match ended {
        Some(_) => first,
        // One the hub has no deploy of runs since it was made, as far as anybody knows.
        None => service
            .running_since
            .or(first)
            .or((service.status == "running").then_some(service.created_at)),
    }
}

/// Notes on the service since when it runs, before the deployments that say so are deleted.
pub async fn keep_start(service: &Service) -> laravel::Result<()> {
    let operations = operations(Some(service.id))
        .await?
        .remove(&service.id)
        .unwrap_or_default();
    let since = up_since(&operations, service);
    if since != service.running_since {
        update!(Service::query().filter(Service::id.eq(service.id)) {
            running_since: since,
            updated_at: service.updated_at,
        })
        .await?;
    }

    Ok(())
}

async fn what_is_up() -> laravel::Result<HashSet<(Option<u64>, String)>> {
    let mut up = HashSet::new();
    for sample in ServerSample::latest_with_containers().await? {
        let containers = sample.containers.map(|containers| containers.0).unwrap_or_default();
        up.extend(
            containers
                .into_iter()
                .filter(|container| container.is_running())
                .filter_map(|container| Some((sample.server_id, container.stack.or(container.database)?))),
        );
    }

    Ok(up)
}

/// The nightly run makes one backup after the other, of the hub, the databases and the services.
async fn night_goes_on() -> laravel::Result<bool> {
    const ACTIVE: [&str; 2] = ["queued", "running"];
    let service = Backup::query()
        .filter(Backup::trigger.eq("schedule"))
        .filter(Backup::status.is_in(ACTIVE));
    let database = DatabaseBackup::query()
        .filter(DatabaseBackup::trigger.eq("schedule"))
        .filter(DatabaseBackup::status.is_in(ACTIVE));
    let hub = HubBackup::query()
        .filter(HubBackup::trigger.eq("schedule"))
        .filter(HubBackup::status.is_in(ACTIVE));

    Ok(service.exists().await? || database.exists().await? || hub.exists().await?)
}

/// The verdict on each service of a project that asked for backups, by its id.
pub async fn in_project(project: &Project, tz: &TimeZone) -> laravel::Result<HashMap<u64, Report>> {
    let enabled: Vec<u64> = backup_plans::in_project(project)
        .await?
        .into_iter()
        .filter(|(_, plan)| plan.enabled)
        .map(|(id, _)| id)
        .collect();
    let mut reports = HashMap::new();
    if enabled.is_empty() {
        return Ok(reports);
    }

    let board = Board::load(tz).await?;
    for service in Service::query().filter(Service::id.is_in(enabled)).get().await? {
        reports.insert(service.id, board.report(&service).await?);
    }

    Ok(reports)
}

/// The verdict on each of these databases, which the hub runs on their own, by its id.
pub async fn of_databases(databases: &[&Database], tz: &TimeZone) -> laravel::Result<HashMap<u64, Report>> {
    if databases.is_empty() {
        return Ok(HashMap::new());
    }
    let board = Board::gather(tz, Some(0), None).await?;

    Ok(databases
        .iter()
        .map(|database| (database.id, board.judge_database(database)))
        .collect())
}

/// How the backups of the hub itself stand. None until it has a recovery key.
pub async fn of_hub(hub: &Hub) -> laravel::Result<Option<Report>> {
    let Some(key) = RecoveryKey::query().order_by(RecoveryKey::id.asc()).first().await? else {
        return Ok(None);
    };
    let destinations = S3Destination::by_priority().await?;
    // Of whichever recovery key.
    let mut attempts: Vec<Attempt> = dumps("hub_backups", "recovery_key_id", None, &destinations)
        .await?
        .into_values()
        .flatten()
        .map(|made| made.attempt)
        .collect();
    attempts.sort_by_key(|attempt| std::cmp::Reverse(attempt.at));
    let plan = Plan {
        enabled: true,
        inherits: false,
        settings: Settings {
            schedule: "daily".into(),
            hour: hub.backup_hour,
            keep: hub.backup_keep,
        },
        since: Some(key.created_at),
    };
    let facts = Facts {
        state: State::Runs,
        storage_since: storage_since(&destinations),
        contents: Contents::Volumes,
        up_since: Some(key.created_at),
        attempts,
        night_goes_on: night_goes_on().await?,
        notes: Vec::new(),
    };

    Ok(Some(standing(&plan, &facts, &laravel::now(), &hub.timezone())))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: &str = "2026-12-28T12:00:00Z";

    fn at(time: &str) -> Timestamp {
        time.parse().unwrap()
    }

    /// On since the start of December.
    fn plan(schedule: &str) -> Plan {
        Plan {
            enabled: true,
            inherits: false,
            since: Some(at("2026-12-01T12:00:00Z")),
            settings: Settings {
                schedule: schedule.into(),
                hour: 3,
                keep: 3,
            },
        }
    }

    fn made(time: &str, outcome: Outcome) -> Attempt {
        Attempt { at: at(time), outcome }
    }

    /// Running since the start of December, with a storage from before.
    fn facts(attempts: Vec<Attempt>) -> Facts {
        Facts {
            state: State::Runs,
            storage_since: Some(at("2026-11-01T00:00:00Z")),
            contents: Contents::Volumes,
            up_since: Some(at("2026-12-01T11:00:00Z")),
            attempts,
            night_goes_on: false,
            notes: Vec::new(),
        }
    }

    fn judged(schedule: &str, facts: &Facts, now: &str) -> Report {
        let now = at(now).to_zoned_datetime(TimeZone::UTC);
        standing(&plan(schedule), facts, &now, &TimeZone::UTC)
    }

    fn found(facts: &Facts) -> Standing {
        judged("daily", facts, NOW).standing
    }

    #[test]
    fn what_is_not_expected_to_be_backed_up_is_never_in_trouble() {
        let old = facts(vec![made("2026-12-02T03:00:00Z", Outcome::Good)]);
        assert_eq!(found(&old), Standing::Stale);

        let mut off = plan("daily");
        off.enabled = false;
        let now = at(NOW).to_zoned_datetime(TimeZone::UTC);
        assert_eq!(standing(&off, &old, &now, &TimeZone::UTC).standing, Standing::Off);
        let idle = Facts {
            state: State::Idle,
            ..old.clone()
        };
        let report = judged("daily", &idle, NOW);
        assert_eq!((report.standing, report.next_at), (Standing::Idle, None));
        assert_eq!(report.last_good_at, Some(at("2026-12-02T03:00:00Z")));
        // Nothing to copy needs no storage either.
        let empty = Facts {
            contents: Contents::Nothing,
            storage_since: None,
            ..old
        };
        assert_eq!(found(&empty), Standing::Nothing);
    }

    #[test]
    fn what_makes_every_backup_impossible_is_said_first() {
        let good = facts(vec![made("2026-12-28T03:00:00Z", Outcome::Good)]);
        assert_eq!(found(&good), Standing::Protected);
        assert_eq!(
            found(&Facts {
                storage_since: None,
                ..good.clone()
            }),
            Standing::Nowhere
        );
        let unreadable = Facts {
            contents: Contents::Unreadable("DB_X is not set".into()),
            ..good
        };
        let report = judged("daily", &unreadable, NOW);
        assert_eq!(report.standing, Standing::Unreadable);
        assert!(report.reason.unwrap().ends_with("DB_X is not set"));
    }

    #[test]
    fn a_window_counts_only_when_the_service_was_on_and_running_as_it_opened() {
        let old = made("2026-11-20T03:00:00Z", Outcome::Good);
        let since = |planned: &str, up: Option<&str>, storage: &str| {
            let plan = Plan {
                since: Some(at(planned)),
                ..plan("daily")
            };
            let facts = Facts {
                up_since: up.map(at),
                storage_since: Some(at(storage)),
                ..facts(vec![old.clone()])
            };
            standing(&plan, &facts, &at(NOW).to_zoned_datetime(TimeZone::UTC), &TimeZone::UTC)
        };
        let (long_ago, today) = ("2026-11-01T00:00:00Z", "2026-12-28T06:55:00Z");

        assert_eq!(since(long_ago, None, long_ago).standing, Standing::Scheduled);
        for (report, why) in [
            (since(long_ago, Some(today), long_ago), "It was not running"),
            (since(today, Some(long_ago), long_ago), "Its schedule is new"),
            (since(long_ago, Some(long_ago), today), "The storage is new"),
        ] {
            assert_eq!(report.standing, Standing::Scheduled);
            assert_eq!(report.reason, None, "nothing has to be done");
            assert!(report.notes[0].starts_with(why), "{why}");
        }
        let running = |up: &str| since(long_ago, Some(up), long_ago).standing;
        assert_eq!(running("2026-12-28T02:59:00Z"), Standing::Missed);
        assert_eq!(running("2026-12-27T03:00:00Z"), Standing::Stale);
    }

    #[test]
    fn a_night_that_was_backed_up_counts_whatever_changed_since() {
        let mut new = plan("daily");
        new.since = Some(at("2026-12-28T10:00:00Z"));
        let now = at(NOW).to_zoned_datetime(TimeZone::UTC);
        let made = facts(vec![made("2026-12-28T03:05:00Z", Outcome::Good)]);
        assert_eq!(
            standing(&new, &made, &now, &TimeZone::UTC).standing,
            Standing::Protected
        );
    }

    #[test]
    fn a_night_without_a_try_is_missed_and_two_make_the_last_one_too_old() {
        let last = facts(vec![made("2026-12-27T03:05:00Z", Outcome::Good)]);
        assert_eq!(
            judged("daily", &last, "2026-12-28T06:59:00Z").standing,
            Standing::Protected
        );
        let missed = judged("daily", &last, "2026-12-28T07:00:00Z");
        assert_eq!(missed.standing, Standing::Missed);
        assert!(missed.reason.unwrap().contains("between 03:00 and 07:00"));
        assert_eq!(missed.next_at, Some(at("2026-12-29T03:00:00Z")));
        assert_eq!(judged("daily", &last, "2026-12-29T07:06:00Z").standing, Standing::Stale);

        // Those that wait behind another one's backup may still get their turn.
        let waits = Facts {
            night_goes_on: true,
            ..last
        };
        assert_eq!(
            judged("daily", &waits, "2026-12-28T08:00:00Z").standing,
            Standing::Protected
        );
        // One by hand makes up for it.
        let by_hand = facts(vec![made("2026-12-28T10:00:00Z", Outcome::Good)]);
        assert_eq!(found(&by_hand), Standing::Protected);
    }

    #[test]
    fn a_week_is_a_week() {
        let last = facts(vec![made("2026-12-20T03:05:00Z", Outcome::Good)]);
        let on = |time: &str| judged("weekly", &last, time);
        assert_eq!(on("2026-12-26T12:00:00Z").standing, Standing::Protected);
        assert_eq!(on("2026-12-26T12:00:00Z").next_at, Some(at("2026-12-27T03:00:00Z")));
        assert_eq!(on("2026-12-27T07:00:00Z").standing, Standing::Missed);
        assert_eq!(on("2027-01-03T06:00:00Z").standing, Standing::Missed);
        assert_eq!(on("2027-01-03T07:06:00Z").standing, Standing::Stale);
    }

    #[test]
    fn a_failed_try_and_a_missing_copy_say_why() {
        let good = made("2026-12-27T03:00:00Z", Outcome::Good);
        let failed = made("2026-12-28T03:00:00Z", Outcome::Failed(Some("disk full".into())));
        let report = judged("daily", &facts(vec![failed.clone(), good.clone()]), NOW);
        assert_eq!(report.standing, Standing::Failed);
        assert_eq!(report.reason.as_deref(), Some("The last try failed: disk full"));
        assert_eq!(found(&facts(vec![failed])), Standing::Stale);
        // A new try is no answer yet.
        let again = made("2026-12-28T11:59:00Z", Outcome::UnderWay);
        assert_eq!(found(&facts(vec![again, good])), Standing::Protected);

        let partial = Outcome::Partial {
            detail: "1 of 2 copies".into(),
            reason: Some("b2: no answer".into()),
        };
        let report = judged("daily", &facts(vec![made("2026-12-28T03:00:00Z", partial)]), NOW);
        assert_eq!(report.standing, Standing::Partial);
        assert_eq!(report.detail.as_deref(), Some("1 of 2 copies"));
        let gone = made("2026-12-28T03:00:00Z", Outcome::Gone);
        assert_eq!(found(&facts(vec![gone])), Standing::Stale);
    }

    #[test]
    fn a_failed_deploy_that_left_containers_running_is_the_reason() {
        let left = Facts {
            state: State::FailedButUp(DEPLOY_FAILED),
            ..facts(vec![made("2026-12-27T03:00:00Z", Outcome::Good)])
        };
        let report = judged("daily", &left, NOW);
        assert_eq!((report.standing, report.next_at), (Standing::Missed, None));
        assert_eq!(report.reason.as_deref(), Some(DEPLOY_FAILED));
    }

    #[test]
    fn sockets_and_clocks_are_no_data() {
        for path in ["/srv/media", "/development", "/home/me/dev", "/runner"] {
            assert!(holds_data(path), "{path}");
        }
        for path in ["/run/podman/podman.sock", "/dev/dri", "/etc/localtime", "/proc"] {
            assert!(!holds_data(path), "{path}");
        }
    }
}
