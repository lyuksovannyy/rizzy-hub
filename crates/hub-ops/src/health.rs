//! Compose's `healthcheck:`, and the waits that hold a deploy until a container is healthy or
//! has finished. The engine runs the checks; the hub only reads its verdict back from `inspect`.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_norway::Value;
use tokio::time::Instant;

use crate::steady::Crashes;
use crate::{OpsError, Result, Runtime};

/// What Docker and Podman use when a check leaves a number out.
const DEFAULT_INTERVAL: Duration = Duration::from_secs(30);
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_RETRIES: u32 = 3;
/// Room for the engine to schedule its first check, and for the hub's own polling.
const SLACK: Duration = Duration::from_secs(30);
/// The longest any one wait may take, whatever a check's own numbers add up to.
pub(crate) const WAIT_CAP: Duration = Duration::from_secs(10 * 60);
/// Longer than any check could sensibly be set to; beyond it a duration is a typo.
const LONGEST_DURATION: Duration = Duration::from_secs(24 * 60 * 60);
const KEYS: &[&str] = &[
    "test",
    "interval",
    "timeout",
    "retries",
    "start_period",
    "start_interval",
    "disable",
];

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Health {
    /// `disable: true` or `test: [NONE]`, which switches off the image's own check too.
    Disabled,
    Check(Healthcheck),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Healthcheck {
    pub test: HealthTest,
    pub interval: Option<Duration>,
    pub timeout: Option<Duration>,
    pub retries: Option<u32>,
    pub start_period: Option<Duration>,
    pub start_interval: Option<Duration>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum HealthTest {
    /// `CMD`: a program and its arguments, run without a shell.
    Exec(Vec<String>),
    /// `CMD-SHELL` or a plain string: run by the container's `/bin/sh -c`.
    Shell(String),
}

impl Health {
    /// Parses a service's `healthcheck:`. `None` when it names no test: tuning only the
    /// image's own check is not supported.
    pub(crate) fn parse(service: &str, value: &Value, warnings: &mut Vec<String>) -> Result<Option<Self>> {
        let map = value
            .as_mapping()
            .ok_or_else(|| invalid(service, "it is not a mapping"))?;
        let unknown: Vec<String> = map
            .keys()
            .map(|key| scalar(key).unwrap_or_default())
            .filter(|key| !KEYS.contains(&key.as_str()))
            .collect();
        if !unknown.is_empty() {
            warnings.push(format!(
                "{service}: ignored unknown healthcheck keys: {}",
                unknown.join(", ")
            ));
        }
        if map.get("disable").and_then(Value::as_bool) == Some(true) {
            return Ok(Some(Self::Disabled));
        }

        let test = match map.get("test") {
            None | Some(Value::Null) => return Ok(None),
            Some(Value::String(line)) if !line.trim().is_empty() => HealthTest::Shell(line.clone()),
            Some(Value::Sequence(items)) => {
                let items: Vec<String> = items.iter().filter_map(scalar).collect();
                match items.split_first().map(|(kind, rest)| (kind.as_str(), rest)) {
                    Some(("NONE", _)) => return Ok(Some(Self::Disabled)),
                    Some(("CMD", rest)) if !rest.is_empty() => HealthTest::Exec(rest.to_vec()),
                    Some(("CMD-SHELL", rest)) if !rest.is_empty() => HealthTest::Shell(rest.join(" ")),
                    _ => return Err(invalid(service, "test must start with CMD, CMD-SHELL or NONE")),
                }
            }
            Some(_) => return Err(invalid(service, "test must be a command line or a list")),
        };
        let words = match &test {
            HealthTest::Exec(args) => args.as_slice(),
            HealthTest::Shell(line) => std::slice::from_ref(line),
        };
        if words.iter().any(|word| word.contains('\0')) {
            return Err(invalid(service, "test contains a NUL byte"));
        }

        let duration = |key: &str| match map.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(value) => {
                let text =
                    scalar(value).ok_or_else(|| invalid(service, &format!("{key} must be a duration such as 10s")))?;
                parse_duration(&text).map(Some).ok_or_else(|| {
                    invalid(
                        service,
                        &format!("{key}: `{text}` is not a duration of at most a day, such as 1m30s"),
                    )
                })
            }
        };
        let retries = match map.get("retries") {
            None | Some(Value::Null) => None,
            Some(value) => Some(
                scalar(value)
                    .and_then(|n| n.parse::<u32>().ok())
                    .ok_or_else(|| invalid(service, "retries must be a whole number"))?,
            ),
        };

        Ok(Some(Self::Check(Healthcheck {
            test,
            interval: duration("interval")?,
            timeout: duration("timeout")?,
            retries,
            start_period: duration("start_period")?,
            start_interval: duration("start_interval")?,
        })))
    }

    /// The `run` flags that set or switch off the check.
    pub(crate) fn run_args(&self, runtime: Runtime) -> Vec<String> {
        let check = match self {
            Self::Disabled => return vec!["--no-healthcheck".into()],
            Self::Check(check) => check,
        };

        let mut args = vec!["--health-cmd".to_owned(), runtime.health_cmd(&check.test)];
        let timings = [
            ("--health-interval", check.interval),
            ("--health-timeout", check.timeout),
            ("--health-start-period", check.start_period),
            (
                "--health-start-interval",
                check.start_interval.filter(|_| runtime.has_health_start_interval()),
            ),
        ];
        for (flag, value) in timings {
            if let Some(value) = value {
                args.extend([flag.to_owned(), engine_duration(value)]);
            }
        }
        if let Some(retries) = check.retries {
            args.extend(["--health-retries".into(), retries.to_string()]);
        }
        args
    }
}

impl Healthcheck {
    pub fn timing(&self) -> Timing {
        Timing {
            start_period: self.start_period,
            interval: self.interval,
            timeout: self.timeout,
            retries: self.retries,
            start_interval: self.start_interval,
        }
    }
}

/// The numbers of a check, whoever wrote it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Timing {
    pub start_period: Option<Duration>,
    pub interval: Option<Duration>,
    pub timeout: Option<Duration>,
    pub retries: Option<u32>,
    /// Between two checks during the start period, where the engine has that.
    pub start_interval: Option<Duration>,
}

impl Timing {
    /// How long a container may take to turn healthy: its start period, then every try at
    /// full length, capped. The engines take a zero for a number that nobody set. Docker 25 to 28
    /// makes the first check only after a start interval, also when that is longer than the start period.
    pub fn limit(&self) -> Duration {
        let set = |duration: Option<Duration>| duration.filter(|duration| !duration.is_zero());
        let interval = set(self.interval).unwrap_or(DEFAULT_INTERVAL);
        let timeout = set(self.timeout).unwrap_or(DEFAULT_TIMEOUT);
        let retries = self.retries.filter(|retries| *retries > 0).unwrap_or(DEFAULT_RETRIES);
        let tries = retries.saturating_add(1);
        let start_period = self.start_period.unwrap_or_default();
        let first_check = set(self.start_interval).filter(|_| !start_period.is_zero());

        start_period
            .max(first_check.unwrap_or_default())
            .saturating_add(interval.saturating_add(timeout).saturating_mul(tries))
            .saturating_add(SLACK)
            .min(WAIT_CAP)
    }
}

/// The check that proves a service's container.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Check {
    pub timing: Timing,
    /// The file says nothing, so the file can also switch it off.
    pub from_image: bool,
}

/// What `inspect` prints of a container's check, whether its image or its `create` brought it.
#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
pub(crate) struct RawCheck {
    test: Option<Vec<String>>,
    /// Nanoseconds, like the others.
    interval: Option<i64>,
    timeout: Option<i64>,
    start_period: Option<i64>,
    /// Docker's alone.
    start_interval: Option<i64>,
    retries: Option<i64>,
}

impl RawCheck {
    /// `None` for one that was switched off.
    pub(crate) fn timing(self) -> Option<Timing> {
        let test = self.test.unwrap_or_default();
        if test.is_empty() || test == ["NONE"] {
            return None;
        }

        let duration = |nanos: Option<i64>| {
            nanos
                .and_then(|nanos| u64::try_from(nanos).ok())
                .map(Duration::from_nanos)
        };

        Some(Timing {
            start_period: duration(self.start_period),
            start_interval: duration(self.start_interval),
            interval: duration(self.interval),
            timeout: duration(self.timeout),
            retries: self.retries.and_then(|retries| u32::try_from(retries).ok()),
        })
    }
}

/// A deploy step that polls a container instead of running a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wait {
    pub service: String,
    pub container: String,
    pub until: Until,
    pub limit: Duration,
    /// The check it waits for, when it is known.
    pub check: Option<Check>,
    /// Another service waits for its health, so its check can't be switched off.
    pub is_needed: bool,
    /// It is through as well when it ended with code 0 before it was healthy.
    pub may_end: bool,
    /// How long a container that keeps crashing gets, in times one without a check has to run. `None`
    /// is the whole limit: a neighbour it may be waiting for has a check and isn't healthy yet.
    pub patience: Option<u32>,
}

impl Wait {
    /// What the container's `state` at this look says. `needs` is how long one without a check has to
    /// run.
    pub(crate) fn judge(&self, state: &State, crashes: &mut Crashes, needs: Duration, now: Instant) -> Verdict {
        let verdict = self.until.verdict(state, self.may_end);
        match verdict {
            Verdict::Failed(reason) if self.until == Until::Healthy && state.is_unhealthy() => {
                return Verdict::Failed(reason + &self.way_out());
            }
            Verdict::Waiting if self.until == Until::Healthy => {}
            verdict => return verdict,
        }
        let patience = self.patience.map(|times| needs * times);

        match crashes.are_hopeless(state.restarts, state.exit(), patience, now) {
            true => Verdict::Failed(crashes.told(state.restarts).unwrap_or_default()),
            false => Verdict::Waiting,
        }
    }

    /// The error for a wait that can't succeed.
    pub(crate) fn failed(&self, reason: &str, state: &State) -> OpsError {
        OpsError::Unhealthy {
            service: self.service.clone(),
            reason: reason.to_owned(),
            said: state.last_check(),
        }
    }

    /// What to do about a check that nobody here wrote and that doesn't pass.
    fn way_out(&self) -> String {
        if !self.check.is_some_and(|check| check.from_image) {
            return String::new();
        }
        let or_none = match self.is_needed {
            true => "",
            false => ", or switch it off there with disable: true",
        };

        format!(
            ". This check comes from its image. Write your own for {} under healthcheck in the Compose file{or_none}",
            self.service
        )
    }

    /// The error for a wait that learned nothing about the container.
    pub(crate) fn unseen(&self, reason: &str) -> OpsError {
        OpsError::Unseen {
            service: self.service.clone(),
            reason: reason.to_owned(),
        }
    }

    /// Why a wait that ran out of time did: how long it was given, and what is known of the container.
    pub(crate) fn timed_out(&self, state: Option<&State>, runtime: Runtime) -> OpsError {
        let mut reason = format!("was not {} within {}s", self.until.done(), self.limit.as_secs());
        if self.limit >= WAIT_CAP {
            reason.push_str(", the hub's cap on any one wait");
        }
        let Some(state) = state else {
            return self.unseen(&reason);
        };
        if self.until == Until::Finished {
            return self.failed(&reason, state);
        }
        if let Some(code) = state.exit() {
            // Without its check it would crash all the same.
            reason.push_str(&format!("; it last exited with code {code}"));
            return self.failed(&reason, state);
        }
        if state.has_checked() {
            reason.push_str(&self.way_out());
            return self.failed(&reason, state);
        }

        reason.push_str("; no check has run since it last started");
        let interval = self.check.and_then(|check| check.timing.interval);
        if runtime.checks_from_the_session() {
            reason.push_str(
                ". Rootless Podman runs them from the user's systemd session: Check server on its page tells whether \
                 that is missing",
            );
        } else if let Some(interval) = interval.filter(|interval| *interval > self.limit) {
            reason.push_str(&format!(". Its interval is {} s", interval.as_secs()));
        }
        reason.push_str(&self.way_out());

        self.unseen(&reason)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Until {
    Healthy,
    /// Exited with code 0, for `service_completed_successfully`.
    Finished,
}

impl Until {
    pub(crate) fn waiting(self) -> &'static str {
        match self {
            Self::Healthy => "waiting to be healthy",
            Self::Finished => "waiting to finish",
        }
    }

    pub(crate) fn done(self) -> &'static str {
        match self {
            Self::Healthy => "healthy",
            Self::Finished => "finished",
        }
    }

    pub(crate) fn verdict(self, state: &State, may_end: bool) -> Verdict {
        let stopped = || Verdict::Failed(format!("exited with code {}", state.exit_code));
        // Not yet started, being started again by its restart policy, or on its way out.
        let between = matches!(
            state.status.as_str(),
            "created" | "configured" | "initialized" | "restarting" | "stopping" | "removing"
        );
        match self {
            _ if state.status == "dead" => Verdict::Failed("is dead".into()),
            // Its last check says nothing about now, and neither does its exit code.
            _ if state.status == "paused" => Verdict::Waiting,
            Self::Finished if state.running || between => Verdict::Waiting,
            Self::Finished if state.exit_code == 0 => Verdict::Done,
            Self::Finished => stopped(),
            // The check is the proof, so an exit alone says nothing. `Crashes` tells when it is hopeless.
            Self::Healthy if between || state.comes_back => Verdict::Waiting,
            Self::Healthy if !state.running && may_end && state.exit_code == 0 => Verdict::Done,
            Self::Healthy if !state.running => stopped(),
            Self::Healthy => match state.health() {
                None => Verdict::Failed("has no health check, so it can't be waited on to be healthy".into()),
                Some(health) if matches!(health.status.as_str(), "" | "none") => {
                    Verdict::Failed("has no health check, so it can't be waited on to be healthy".into())
                }
                Some(health) if health.status == "healthy" => Verdict::Done,
                Some(health) if health.status == "unhealthy" => Verdict::Failed("turned unhealthy".into()),
                Some(_) => Verdict::Waiting,
            },
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    Done,
    Waiting,
    Failed(String),
}

/// A container's restart policy as `inspect` prints it.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
pub(crate) struct RestartPolicy {
    pub name: String,
    pub maximum_retry_count: u32,
}

/// How a container stands that doesn't run.
pub(crate) struct Down<'a> {
    pub status: &'a str,
    pub exit_code: i64,
    pub restarts: i64,
    pub stopped_by_user: bool,
}

impl RestartPolicy {
    /// Whether the engine is about to start a container again though it calls it `exited`.
    pub(crate) fn brings_back(&self, down: &Down<'_>, runtime: Runtime) -> bool {
        let is_tried_again = match self.name.as_str() {
            "always" | "unless-stopped" => true,
            "on-failure" => {
                let times = i64::from(self.maximum_retry_count);
                down.exit_code != 0 && (times == 0 || down.restarts < times)
            }
            _ => false,
        };

        is_tried_again
            && matches!(down.status, "exited" | "stopped")
            && !down.stopped_by_user
            && !runtime.says_restarting()
    }
}

/// What `inspect` says about a container, as far as a wait cares. Podman before 4 called the
/// health field `Healthcheck`.
#[derive(Debug, Deserialize)]
pub(crate) struct State {
    #[serde(rename = "Status", default)]
    status: String,
    #[serde(rename = "Running", default)]
    running: bool,
    #[serde(rename = "ExitCode", default)]
    exit_code: i64,
    #[serde(rename = "Health", default)]
    health: Option<HealthState>,
    #[serde(rename = "Healthcheck", default)]
    healthcheck: Option<HealthState>,
    /// Podman's.
    #[serde(rename = "StoppedByUser", default)]
    stopped_by_user: bool,
    /// Stands beside `State` in what `inspect` prints.
    #[serde(skip)]
    restarts: i64,
    /// Its engine is about to start it again.
    #[serde(skip)]
    comes_back: bool,
}

#[derive(Debug, Deserialize)]
struct HealthState {
    #[serde(rename = "Status", default)]
    status: String,
    #[serde(rename = "Log", default)]
    log: Option<Vec<Probe>>,
}

#[derive(Debug, Deserialize)]
struct Probe {
    #[serde(rename = "ExitCode", default)]
    exit_code: i64,
    #[serde(rename = "Output", default)]
    output: String,
}

#[derive(Deserialize)]
struct Inspected {
    #[serde(rename = "State")]
    state: State,
    #[serde(rename = "RestartCount", default)]
    restarts: i64,
    #[serde(rename = "HostConfig", default)]
    host_config: InspectedHostConfig,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct InspectedHostConfig {
    restart_policy: RestartPolicy,
}

impl State {
    /// The state of the one container `inspect --type container` printed.
    pub(crate) fn parse(json: &str, runtime: Runtime) -> std::result::Result<Self, String> {
        let inspected: Vec<Inspected> = serde_json::from_str(json).map_err(|e| e.to_string())?;

        inspected
            .into_iter()
            .next()
            .map(|found| {
                let down = Down {
                    status: &found.state.status,
                    exit_code: found.state.exit_code,
                    restarts: found.restarts,
                    stopped_by_user: found.state.stopped_by_user,
                };
                State {
                    comes_back: found.host_config.restart_policy.brings_back(&down, runtime),
                    restarts: found.restarts,
                    ..found.state
                }
            })
            .ok_or_else(|| "no such container".to_owned())
    }

    /// How its last run ended, while it is down.
    fn exit(&self) -> Option<i64> {
        matches!(self.status.as_str(), "exited" | "stopped" | "restarting").then_some(self.exit_code)
    }

    fn health(&self) -> Option<&HealthState> {
        self.health.as_ref().or(self.healthcheck.as_ref())
    }

    /// Whether the engine has run the check at least once.
    fn has_checked(&self) -> bool {
        self.health()
            .and_then(|h| h.log.as_ref())
            .is_some_and(|log| !log.is_empty())
    }

    /// `(exit 1): <output>`, when the last check printed something.
    fn last_check(&self) -> Option<String> {
        let probe = self.health()?.log.as_ref()?.last()?;
        let output = probe.output.trim();
        if output.is_empty() {
            return None;
        }
        let output = match output.char_indices().nth(300) {
            Some((at, _)) => format!("{}…", &output[..at]),
            None => output.to_owned(),
        };

        Some(format!("(exit {}): {output}", probe.exit_code))
    }

    /// It runs, and its check says no.
    fn is_unhealthy(&self) -> bool {
        self.running && self.health().is_some_and(|health| health.status == "unhealthy")
    }
}

/// Compose durations: a number and a unit (`us`, `ms`, `s`, `m`, `h`), repeated, as in `1m30s`.
fn parse_duration(text: &str) -> Option<Duration> {
    if text == "0" {
        return Some(Duration::ZERO);
    }
    if text.is_empty() {
        return None;
    }

    let mut total = Duration::ZERO;
    let mut rest = text;
    while !rest.is_empty() {
        let number_end = rest
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(rest.len());
        let (number, after) = rest.split_at(number_end);
        let unit_end = after
            .find(|c: char| c.is_ascii_digit() || c == '.')
            .unwrap_or(after.len());
        let (unit, after) = after.split_at(unit_end);
        let scale = match unit {
            "us" | "µs" => 1e-6,
            "ms" => 1e-3,
            "s" => 1.0,
            "m" => 60.0,
            "h" => 3600.0,
            _ => return None,
        };
        let part = Duration::try_from_secs_f64(number.parse::<f64>().ok()? * scale).ok()?;
        total = total.checked_add(part)?;
        rest = after;
    }

    (total <= LONGEST_DURATION).then_some(total)
}

/// A duration as both engines' Go-style flags take it.
fn engine_duration(duration: Duration) -> String {
    if duration.subsec_nanos() == 0 {
        format!("{}s", duration.as_secs())
    } else {
        format!("{}ms", duration.as_millis().max(1))
    }
}

fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn invalid(service: &str, message: &str) -> OpsError {
    OpsError::Invalid {
        what: "healthcheck",
        value: format!("{service}: {message}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(yaml: &str) -> Result<Option<Health>> {
        Health::parse("db", &serde_norway::from_str(yaml).unwrap(), &mut Vec::new())
    }

    fn check(yaml: &str) -> Healthcheck {
        match parse(yaml).unwrap() {
            Some(Health::Check(check)) => check,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn every_test_form_parses() {
        assert_eq!(
            check("{test: pg_isready -U app}").test,
            HealthTest::Shell("pg_isready -U app".into())
        );
        assert_eq!(
            check("{test: [CMD, pg_isready, -U, app]}").test,
            HealthTest::Exec(vec!["pg_isready".into(), "-U".into(), "app".into()])
        );
        assert_eq!(
            check("{test: [CMD-SHELL, 'curl -f http://localhost || exit 1']}").test,
            HealthTest::Shell("curl -f http://localhost || exit 1".into())
        );
        assert_eq!(parse("{test: [NONE]}").unwrap(), Some(Health::Disabled));
        assert_eq!(
            parse("{disable: true, test: [CMD, x]}").unwrap(),
            Some(Health::Disabled)
        );
        assert_eq!(parse("{interval: 5s}").unwrap(), None);

        for refused in [
            "{test: [CURL, x]}",
            "{test: [CMD]}",
            "{test: ''}",
            "{test: {a: b}}",
            "x",
        ] {
            assert!(parse(refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn durations_and_retries_parse() {
        let check = check("{test: [CMD, x], interval: 1m30s, timeout: 500ms, start_period: 1.5s, retries: 5}");

        assert_eq!(check.interval, Some(Duration::from_secs(90)));
        assert_eq!(check.timeout, Some(Duration::from_millis(500)));
        assert_eq!(check.start_period, Some(Duration::from_millis(1500)));
        assert_eq!(check.retries, Some(5));
        assert_eq!(parse_duration("0"), Some(Duration::ZERO));
        assert_eq!(parse_duration("2h"), Some(Duration::from_secs(7200)));
        for refused in ["", "10", "5x", "s", "-1s"] {
            assert_eq!(parse_duration(refused), None, "{refused}");
        }
        assert!(parse("{test: [CMD, x], interval: soon}").is_err());
        assert!(parse("{test: [CMD, x], retries: -1}").is_err());
    }

    #[test]
    fn the_wait_is_bounded_by_the_checks_own_numbers() {
        let quick = check("{test: [CMD, x], interval: 1s, timeout: 2s, retries: 2, start_period: 10s}");
        assert_eq!(quick.timing().limit(), Duration::from_secs(10 + 3 * 3 + 30));

        let slow = check("{test: [CMD, x], interval: 10m}");
        assert_eq!(slow.timing().limit(), WAIT_CAP);

        let most = check("{test: [CMD, x], interval: 24h, timeout: 24h, start_period: 24h, retries: 4294967295}");
        assert_eq!(most.timing().limit(), WAIT_CAP);

        for (yaml, seconds) in [
            // The hub's own database block, one that is nothing but a test, and the example on the page.
            (
                "{test: x, interval: 10s, timeout: 5s, retries: 5, start_period: 30s}",
                150,
            ),
            ("{test: x}", 270),
            (
                "{test: x, interval: 10s, timeout: 5s, retries: 3, start_period: 30s}",
                120,
            ),
            (
                "{test: x, interval: 0s, timeout: 0s, retries: 0, start_period: 0s}",
                270,
            ),
        ] {
            assert_eq!(check(yaml).timing().limit(), Duration::from_secs(seconds), "{yaml}");
        }
        // Authentik's own on Docker, which keeps the numbers it left out as zeroes.
        let authentik = r#"{"Test":["CMD","ak","healthcheck"],"Interval":30000000000,"Timeout":30000000000,"StartPeriod":120000000000,"Retries":3}"#;
        let raw: RawCheck = serde_json::from_str(authentik).unwrap();
        assert_eq!(raw.timing().unwrap().limit(), Duration::from_secs(390));
    }

    #[test]
    fn absurd_durations_are_refused_instead_of_overflowing() {
        for yaml in [
            "{test: [CMD, x], interval: 10000000000000000000s10000000000000000000s}",
            "{test: [CMD, x], interval: 5000000000000000h}",
            "{test: [CMD, x], timeout: 25h}",
        ] {
            let error = parse(yaml).unwrap_err().to_string();
            assert!(error.contains("at most a day"), "{yaml}: {error}");
        }
        assert_eq!(parse_duration("18446744073709551615s1s"), None);
    }

    #[test]
    fn parsing_is_strict_about_what_it_cannot_honour() {
        let mut warnings = Vec::new();
        let value = serde_norway::from_str("{test: [CMD, x], retry: 3, start_interval: 1s, retries: '5'}").unwrap();
        let Some(Health::Check(check)) = Health::parse("db", &value, &mut warnings).unwrap() else {
            panic!()
        };

        assert_eq!(warnings, ["db: ignored unknown healthcheck keys: retry"]);
        assert_eq!(check.retries, Some(5));
        assert_eq!(check.start_interval, Some(Duration::from_secs(1)));
        let check = Health::Check(check);
        let passes = |runtime| check.run_args(runtime).contains(&"--health-start-interval".to_owned());
        assert!(passes(Runtime::Docker));
        assert!(!passes(Runtime::Podman), "Podman 5.4 has no such flag");
        assert!(parse("{test: [CMD, x], interval: [5s]}").is_err());
        assert!(parse("{test: [CMD, x], retries: five}").is_err());
        assert!(parse("{test: [CMD, \"a\\0b\"]}").is_err());
        assert!(parse("{test: \"true\\0\"}").is_err());
    }

    #[test]
    fn both_engines_get_the_test_as_one_shell_line() {
        let exec = Health::Check(check(
            "{test: [CMD, sh, -c, 'echo \"it''s up\"'], interval: 2s, timeout: 1500ms, retries: 4, start_period: 0s}",
        ));

        assert_eq!(
            exec.run_args(Runtime::Podman),
            [
                "--health-cmd",
                r#"sh -c "echo \"it's up\"""#,
                "--health-interval",
                "2s",
                "--health-timeout",
                "1500ms",
                "--health-start-period",
                "0s",
                "--health-retries",
                "4",
            ]
        );
        let docker = exec.run_args(Runtime::Docker);
        assert_eq!(docker[1], r#"sh -c "echo \"it's up\"""#);
        assert_eq!(shlex::split(&docker[1]).unwrap(), ["sh", "-c", "echo \"it's up\""]);

        let shell = Health::Check(check("{test: '[ -f /ready ]'}"));
        assert_eq!(shell.run_args(Runtime::Podman), ["--health-cmd", "[ -f /ready ]"]);
        // Podman would read a line that is a JSON list as the exec form.
        let listy = Health::Check(check(r#"{test: '["true"]'}"#));
        assert_eq!(listy.run_args(Runtime::Podman), ["--health-cmd", r#"eval '["true"]'"#]);
        assert_eq!(listy.run_args(Runtime::Docker), ["--health-cmd", r#"["true"]"#]);
        assert_eq!(shell.run_args(Runtime::Docker), ["--health-cmd", "[ -f /ready ]"]);
        assert_eq!(Health::Disabled.run_args(Runtime::Docker), ["--no-healthcheck"]);
    }

    fn state(json: &str) -> State {
        State::parse(&format!(r#"[{{"State": {json}}}]"#), Runtime::Podman).unwrap()
    }

    #[test]
    fn inspect_output_decides_the_wait() {
        let starting =
            state(r#"{"Status": "running", "Running": true, "Health": {"Status": "starting", "Log": null}}"#);
        let healthy = state(r#"{"Status": "running", "Running": true, "Healthcheck": {"Status": "healthy"}}"#);
        let unhealthy = state(
            r#"{"Status": "running", "Running": true, "Health": {"Status": "unhealthy",
                "Log": [{"ExitCode": 1, "Output": "old"}, {"ExitCode": 2, "Output": "refused\n"}]}}"#,
        );
        let silent = state(
            r#"{"Status": "running", "Running": true, "Health": {"Status": "unhealthy",
                "Log": [{"ExitCode": 1, "Output": ""}]}}"#,
        );
        let unchecked = state(r#"{"Status": "running", "Running": true}"#);
        let finished = state(r#"{"Status": "exited", "Running": false, "ExitCode": 0}"#);
        let created = state(r#"{"Status": "created", "Running": false, "Health": {"Status": "starting"}}"#);
        let restarting = state(r#"{"Status": "restarting", "Running": false, "ExitCode": 1}"#);
        let podman4 = state(r#"{"Status": "running", "Running": true, "Health": {"Status": ""}}"#);
        let disabled = state(r#"{"Status": "running", "Running": true, "Health": {"Status": "none"}}"#);
        let crashed = state(r#"{"Status": "exited", "Running": false, "ExitCode": 3}"#);

        assert_eq!(Until::Healthy.verdict(&starting, false), Verdict::Waiting);
        assert_eq!(Until::Healthy.verdict(&healthy, false), Verdict::Done);
        assert_eq!(
            Until::Healthy.verdict(&unhealthy, false),
            Verdict::Failed("turned unhealthy".into())
        );
        assert_eq!(
            unhealthy.last_check().as_deref(),
            Some("(exit 2): refused"),
            "it can hold a password, so it stands apart"
        );
        assert_eq!(
            Until::Healthy.verdict(&silent, false),
            Verdict::Failed("turned unhealthy".into())
        );
        assert_eq!(silent.last_check(), None);
        assert!(
            matches!(Until::Healthy.verdict(&unchecked, false), Verdict::Failed(m) if m.contains("no health check"))
        );
        assert_eq!(
            Until::Healthy.verdict(&crashed, false),
            Verdict::Failed("exited with code 3".into())
        );
        assert_eq!(Until::Healthy.verdict(&created, false), Verdict::Waiting);
        assert_eq!(Until::Healthy.verdict(&restarting, false), Verdict::Waiting);
        assert_eq!(Until::Finished.verdict(&restarting, false), Verdict::Waiting);
        assert_eq!(
            Until::Healthy.verdict(&finished, true),
            Verdict::Done,
            "it may end, and did well"
        );
        assert!(matches!(Until::Healthy.verdict(&crashed, true), Verdict::Failed(_)));
        for no_check in [&podman4, &disabled] {
            assert!(
                matches!(Until::Healthy.verdict(no_check, false), Verdict::Failed(m) if m.contains("no health check"))
            );
        }
        assert_eq!(Until::Finished.verdict(&unchecked, false), Verdict::Waiting);
        assert_eq!(Until::Finished.verdict(&finished, false), Verdict::Done);
        assert!(matches!(Until::Finished.verdict(&crashed, false), Verdict::Failed(_)));
        assert!(State::parse("[]", Runtime::Podman).is_err());
    }

    #[test]
    fn a_container_that_neither_runs_nor_ended_proves_nothing() {
        let healthy = r#""Health": {"Status": "healthy"}"#;
        for (status, running, finished, is_healthy) in [
            ("exited", false, "done", "failed"),
            ("stopped", false, "done", "failed"),
            ("stopping", false, "waiting", "waiting"),
            ("removing", false, "waiting", "waiting"),
            ("paused", true, "waiting", "waiting"),
            ("paused", false, "waiting", "waiting"),
            ("dead", false, "failed", "failed"),
            ("running", true, "waiting", "done"),
        ] {
            let state = state(&format!(
                r#"{{"Status": "{status}", "Running": {running}, "ExitCode": 0, {healthy}}}"#
            ));
            let word = |until: Until| match until.verdict(&state, false) {
                Verdict::Done => "done",
                Verdict::Waiting => "waiting",
                Verdict::Failed(_) => "failed",
            };

            assert_eq!(word(Until::Finished), finished, "{status}");
            assert_eq!(word(Until::Healthy), is_healthy, "{status}");
        }
    }

    #[test]
    fn an_exit_counts_only_where_nothing_starts_it_again() {
        let word = |policy: &str, restarts: u32, by_user: bool, runtime| {
            let json = format!(
                r#"[{{"RestartCount":{restarts},"State":{{"Status":"exited","ExitCode":1,"StoppedByUser":{by_user}}},
                    "HostConfig":{{"RestartPolicy":{policy}}}}}]"#
            );
            Until::Healthy.verdict(&State::parse(&json, runtime).unwrap(), false)
        };
        let failed = Verdict::Failed("exited with code 1".into());
        let three = r#"{"Name":"on-failure","MaximumRetryCount":3}"#;

        for (policy, restarts, by_user, runtime, waits) in [
            (r#"{"Name":"always"}"#, 9, false, Runtime::Podman, true),
            (r#"{"Name":"no"}"#, 0, false, Runtime::Podman, false),
            (three, 2, false, Runtime::Podman, true),
            (three, 3, false, Runtime::Podman, false),
            (r#"{"Name":"always"}"#, 0, true, Runtime::Podman, false),
            // Docker says `restarting` of one it starts again.
            (r#"{"Name":"always"}"#, 9, false, Runtime::Docker, false),
        ] {
            let expected = if waits { &Verdict::Waiting } else { &failed };
            assert_eq!(
                &word(policy, restarts, by_user, runtime),
                expected,
                "{policy} {restarts} {by_user}"
            );
        }
    }

    #[test]
    fn a_wait_gives_up_on_what_still_crashes() {
        const WATCH: Duration = Duration::from_secs(5);
        // Each look has whether it runs, how often it was started again, and the seconds since the first.
        type Looks = Vec<(bool, i64, u64)>;
        let up_all_the_time: Looks = (0..=60).map(|second| (true, second as i64, second)).collect();
        let long_down: Looks = (0..=55)
            .map(|second| (false, 9, second))
            .chain([(true, 10, 56), (true, 10, 90)])
            .collect();
        for (name, looks, watch, patience, given_up_at) in [
            (
                "good since its database answered",
                vec![(false, 5, 0), (false, 9, 3), (true, 9, 4), (true, 9, 40)],
                WATCH,
                Some(3),
                None,
            ),
            ("up at every look", up_all_the_time.clone(), WATCH, Some(3), Some(15)),
            (
                "beside one without a check",
                up_all_the_time.clone(),
                WATCH,
                Some(12),
                Some(60),
            ),
            ("beside one that isn't healthy yet", up_all_the_time, WATCH, None, None),
            ("a start that was still due", long_down, WATCH, Some(3), None),
            (
                "the start that was due failed too",
                vec![(false, 9, 0), (false, 10, 40)],
                WATCH,
                Some(3),
                Some(40),
            ),
            (
                "five are too few",
                vec![(false, 0, 0), (false, 4, 40)],
                WATCH,
                Some(3),
                None,
            ),
            (
                "nothing to watch for",
                vec![(false, 8, 0)],
                Duration::ZERO,
                Some(3),
                Some(0),
            ),
        ] {
            let wait = Wait {
                service: "db".into(),
                container: "s-db".into(),
                until: Until::Healthy,
                limit: WAIT_CAP,
                check: None,
                is_needed: false,
                may_end: false,
                patience,
            };
            let start = Instant::now();
            let mut crashes = Crashes::default();
            let given_up = looks.into_iter().find_map(|(is_up, restarts, second)| {
                let status = if is_up { "running" } else { "exited" };
                let json = format!(
                    r#"[{{"RestartCount":{restarts},"State":{{"Status":"{status}","Running":{is_up},"ExitCode":2,
                        "Health":{{"Status":"starting"}}}},"HostConfig":{{"RestartPolicy":{{"Name":"always"}}}}}}]"#
                );
                let state = State::parse(&json, Runtime::Podman).unwrap();
                let now = start + Duration::from_secs(second);
                match wait.judge(&state, &mut crashes, watch, now) {
                    Verdict::Failed(reason) => Some((second, reason)),
                    verdict => {
                        assert_eq!(verdict, Verdict::Waiting, "{name}");
                        None
                    }
                }
            });
            assert_eq!(
                given_up.as_ref().map(|(second, _)| *second),
                given_up_at,
                "{name}: {given_up:?}"
            );
        }
    }

    #[test]
    fn a_failed_wait_says_why_it_ran_out() {
        let wait = Wait {
            service: "db".into(),
            container: "s-db".into(),
            until: Until::Healthy,
            limit: WAIT_CAP,
            check: None,
            is_needed: false,
            may_end: false,
            patience: None,
        };
        let never_checked =
            state(r#"{"Status": "running", "Running": true, "Health": {"Status": "starting", "Log": []}}"#);

        let podman = wait.timed_out(Some(&never_checked), Runtime::Podman).to_string();
        assert_eq!(
            podman,
            "db was not healthy within 600s, the hub's cap on any one wait; no check has run since it last started. \
             Rootless Podman runs them from the user's systemd session: Check server on its page tells whether that is \
             missing"
        );
        let docker = |seconds: u64| {
            let timing = Timing {
                interval: Some(Duration::from_secs(seconds)),
                ..Timing::default()
            };
            let wait = Wait {
                check: Some(Check {
                    timing,
                    from_image: false,
                }),
                ..wait.clone()
            };
            wait.timed_out(Some(&never_checked), Runtime::Docker).to_string()
        };
        assert!(
            docker(30).ends_with("no check has run since it last started"),
            "{}",
            docker(30)
        );
        assert!(
            docker(900).ends_with("it last started. Its interval is 900 s"),
            "{}",
            docker(900)
        );

        // One that crashed until its time was up has no use for any of that.
        let crashing = state(r#"{"Status": "exited", "Running": false, "ExitCode": 3}"#);
        assert!(matches!(
            wait.timed_out(Some(&crashing), Runtime::Podman),
            OpsError::Unhealthy { reason, .. } if reason.ends_with("any one wait; it last exited with code 3")
        ));
    }

    #[test]
    fn a_check_of_the_image_says_so() {
        let of = |from_image: bool, is_needed: bool| Wait {
            service: "web".into(),
            container: "s-web".into(),
            until: Until::Healthy,
            limit: Duration::from_secs(150),
            check: Some(Check {
                timing: Timing::default(),
                from_image,
            }),
            is_needed,
            may_end: false,
            patience: Some(3),
        };
        let judged = |wait: &Wait, state: &State| match wait.judge(
            state,
            &mut Crashes::default(),
            Duration::ZERO,
            Instant::now(),
        ) {
            Verdict::Failed(reason) => reason,
            verdict => panic!("{verdict:?}"),
        };
        let says = ". This check comes from its image. Write your own for web under healthcheck in the Compose file, or \
                    switch it off there with disable: true";
        let unhealthy = state(r#"{"Status": "running", "Running": true, "Health": {"Status": "unhealthy"}}"#);
        let starting = state(
            r#"{"Status": "running", "Running": true, "Health": {"Status": "starting", "Log": [{"ExitCode": 1}]}}"#,
        );
        let never = state(r#"{"Status": "running", "Running": true, "Health": {"Status": "starting"}}"#);
        let crashed = state(r#"{"Status": "exited", "Running": false, "ExitCode": 3}"#);

        assert_eq!(judged(&of(true, false), &unhealthy), format!("turned unhealthy{says}"));
        assert_eq!(judged(&of(false, false), &unhealthy), "turned unhealthy");
        assert_eq!(judged(&of(true, false), &crashed), "exited with code 3");
        let needed = judged(&of(true, true), &unhealthy);
        assert!(needed.ends_with("under healthcheck in the Compose file"), "{needed}");
        for (state, runtime) in [
            (&starting, Runtime::Podman),
            (&never, Runtime::Podman),
            (&never, Runtime::Docker),
        ] {
            let out = |from_image| of(from_image, false).timed_out(Some(state), runtime).to_string();
            assert!(out(true).ends_with(says), "{}", out(true));
            assert!(!out(false).contains("image"), "{}", out(false));
        }
    }
}
