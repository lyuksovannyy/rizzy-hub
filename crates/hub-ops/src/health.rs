//! Compose's `healthcheck:`, and the waits that hold a deploy until a container is healthy or
//! has finished. The engine runs the checks; the hub only reads its verdict back from `inspect`.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_norway::Value;

use crate::rollout::TRIAL_RESTARTS;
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
    /// How long a container may take to turn healthy: its start period, then every try at
    /// full length, capped.
    pub fn limit(&self) -> Duration {
        let interval = self.interval.unwrap_or(DEFAULT_INTERVAL);
        let timeout = self.timeout.unwrap_or(DEFAULT_TIMEOUT);
        let tries = self.retries.unwrap_or(DEFAULT_RETRIES).saturating_add(1);

        self.start_period
            .unwrap_or_default()
            .saturating_add(interval.saturating_add(timeout).saturating_mul(tries))
            .saturating_add(SLACK)
            .min(WAIT_CAP)
    }
}

/// A deploy step that polls a container instead of running a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wait {
    pub service: String,
    pub container: String,
    pub until: Until,
    pub limit: Duration,
}

impl Wait {
    /// The error for a wait that can't succeed.
    pub(crate) fn failed(&self, reason: &str) -> OpsError {
        OpsError::Unhealthy {
            service: self.service.clone(),
            reason: reason.to_owned(),
        }
    }

    /// The error for a wait that learned nothing about the container.
    pub(crate) fn unseen(&self, reason: &str) -> OpsError {
        OpsError::Unseen {
            service: self.service.clone(),
            reason: reason.to_owned(),
        }
    }

    /// Why a wait that ran out of time did: how long it was given and, when the engine never
    /// ran a check, the likely reason.
    pub(crate) fn timed_out(&self, state: Option<&State>, runtime: Runtime) -> OpsError {
        let mut reason = format!("was not {} within {}s", self.until.done(), self.limit.as_secs());
        if self.limit >= WAIT_CAP {
            reason.push_str(", the hub's cap on any one wait");
        }
        match state {
            Some(state) if self.until == Until::Healthy && !state.has_checked() => {
                reason.push_str("; no health check ever ran");
                if runtime == Runtime::Podman {
                    reason.push_str(
                        ". Rootless Podman runs checks from the user's systemd session, so it is missing \
                         (linger off or no user D-Bus): click Check server on its page",
                    );
                }
                return self.unseen(&reason);
            }
            Some(state) => reason.push_str(&state.last_check()),
            None => return self.unseen(&reason),
        }

        self.failed(&reason)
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

    pub(crate) fn verdict(self, state: &State) -> Verdict {
        let stopped = || Verdict::Failed(format!("exited with code {}{}", state.exit_code, state.last_check()));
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
            // Docker goes on starting it for as long as nobody stops it.
            Self::Healthy if state.status == "restarting" && state.restarts >= TRIAL_RESTARTS => {
                Verdict::Failed(format!(
                    "exited with code {} and was started again {} times{}",
                    state.exit_code,
                    state.restarts,
                    state.last_check()
                ))
            }
            Self::Healthy if between => Verdict::Waiting,
            Self::Healthy if !state.running => stopped(),
            Self::Healthy => match state.health() {
                None => Verdict::Failed("has no health check, so it can't be waited on to be healthy".into()),
                Some(health) if matches!(health.status.as_str(), "" | "none") => {
                    Verdict::Failed("has no health check, so it can't be waited on to be healthy".into())
                }
                Some(health) if health.status == "healthy" => Verdict::Done,
                Some(health) if health.status == "unhealthy" => {
                    Verdict::Failed(format!("turned unhealthy{}", state.last_check()))
                }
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
    /// Stands beside `State` in what `inspect` prints.
    #[serde(skip)]
    restarts: i64,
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
}

impl State {
    /// The state of the one container `inspect --type container` printed.
    pub(crate) fn parse(json: &str) -> std::result::Result<Self, String> {
        let inspected: Vec<Inspected> = serde_json::from_str(json).map_err(|e| e.to_string())?;

        inspected
            .into_iter()
            .next()
            .map(|found| State {
                restarts: found.restarts,
                ..found.state
            })
            .ok_or_else(|| "no such container".to_owned())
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

    /// `; last check (exit 1): <output>`, or nothing when no check has run yet.
    pub(crate) fn last_check(&self) -> String {
        let Some(probe) = self.health().and_then(|h| h.log.as_ref()).and_then(|log| log.last()) else {
            return String::new();
        };
        let output = probe.output.trim();
        let output = match output.char_indices().nth(300) {
            _ if output.is_empty() => String::new(),
            Some((at, _)) => format!(": {}…", &output[..at]),
            None => format!(": {output}"),
        };

        format!("; last check (exit {}){output}", probe.exit_code)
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
        assert_eq!(quick.limit(), Duration::from_secs(10 + 3 * 3 + 30));

        let slow = check("{test: [CMD, x], interval: 10m}");
        assert_eq!(slow.limit(), WAIT_CAP);

        let most = check("{test: [CMD, x], interval: 24h, timeout: 24h, start_period: 24h, retries: 4294967295}");
        assert_eq!(most.limit(), WAIT_CAP);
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
        State::parse(&format!(r#"[{{"State": {json}}}]"#)).unwrap()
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

        assert_eq!(Until::Healthy.verdict(&starting), Verdict::Waiting);
        assert_eq!(Until::Healthy.verdict(&healthy), Verdict::Done);
        assert_eq!(
            Until::Healthy.verdict(&unhealthy),
            Verdict::Failed("turned unhealthy; last check (exit 2): refused".into())
        );
        assert_eq!(
            Until::Healthy.verdict(&silent),
            Verdict::Failed("turned unhealthy; last check (exit 1)".into())
        );
        assert!(matches!(Until::Healthy.verdict(&unchecked), Verdict::Failed(m) if m.contains("no health check")));
        assert_eq!(
            Until::Healthy.verdict(&crashed),
            Verdict::Failed("exited with code 3".into())
        );
        assert_eq!(Until::Healthy.verdict(&created), Verdict::Waiting);
        assert_eq!(Until::Healthy.verdict(&restarting), Verdict::Waiting);
        assert_eq!(Until::Finished.verdict(&restarting), Verdict::Waiting);
        let hopeless = r#"[{"RestartCount":6,"State":{"Status":"restarting","ExitCode":1}}]"#;
        assert_eq!(
            Until::Healthy.verdict(&State::parse(hopeless).unwrap()),
            Verdict::Failed("exited with code 1 and was started again 6 times".into())
        );
        for no_check in [&podman4, &disabled] {
            assert!(matches!(Until::Healthy.verdict(no_check), Verdict::Failed(m) if m.contains("no health check")));
        }
        assert_eq!(Until::Finished.verdict(&unchecked), Verdict::Waiting);
        assert_eq!(Until::Finished.verdict(&finished), Verdict::Done);
        assert!(matches!(Until::Finished.verdict(&crashed), Verdict::Failed(_)));
        assert!(State::parse("[]").is_err());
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
            let word = |until: Until| match until.verdict(&state) {
                Verdict::Done => "done",
                Verdict::Waiting => "waiting",
                Verdict::Failed(_) => "failed",
            };

            assert_eq!(word(Until::Finished), finished, "{status}");
            assert_eq!(word(Until::Healthy), is_healthy, "{status}");
        }
    }

    #[test]
    fn a_failed_wait_says_why_it_ran_out() {
        let wait = Wait {
            service: "db".into(),
            container: "s-db".into(),
            until: Until::Healthy,
            limit: WAIT_CAP,
        };
        let never_checked =
            state(r#"{"Status": "running", "Running": true, "Health": {"Status": "starting", "Log": []}}"#);

        let podman = wait.timed_out(Some(&never_checked), Runtime::Podman).to_string();
        assert!(
            podman.starts_with("db was not healthy within 600s, the hub's cap"),
            "{podman}"
        );
        assert!(podman.contains("no health check ever ran") && podman.contains("click Check server on its page"));
        assert!(
            !wait
                .timed_out(Some(&never_checked), Runtime::Docker)
                .to_string()
                .contains("systemd")
        );
    }
}
