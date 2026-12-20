//! Compose's `healthcheck:`, and the waits that hold a deploy until a container is healthy or
//! has finished. The engine runs the checks; the hub only reads its verdict back from `inspect`.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_norway::Value;

use crate::{OpsError, Result, Runtime};

/// What Docker and Podman use when a check leaves a number out.
const DEFAULT_INTERVAL: Duration = Duration::from_secs(30);
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_RETRIES: u32 = 3;
/// Room for the engine to schedule its first check, and for the hub's own polling.
const SLACK: Duration = Duration::from_secs(30);
/// The longest any one wait may take, whatever a check's own numbers add up to.
pub(crate) const WAIT_CAP: Duration = Duration::from_secs(10 * 60);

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
    pub(crate) fn parse(service: &str, value: &Value) -> Result<Option<Self>> {
        let map = value
            .as_mapping()
            .ok_or_else(|| invalid(service, "it is not a mapping"))?;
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

        let duration = |key: &str| {
            map.get(key)
                .and_then(scalar)
                .map(|text| {
                    parse_duration(&text).ok_or_else(|| invalid(service, &format!("{key}: `{text}` is not a duration")))
                })
                .transpose()
        };
        let retries = match map.get("retries") {
            None => None,
            Some(value) => Some(
                value
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or_else(|| invalid(service, "retries must be a whole number"))?,
            ),
        };

        Ok(Some(Self::Check(Healthcheck {
            test,
            interval: duration("interval")?,
            timeout: duration("timeout")?,
            retries,
            start_period: duration("start_period")?,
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

        (self.start_period.unwrap_or_default() + (interval + timeout).saturating_mul(tries) + SLACK).min(WAIT_CAP)
    }

    /// The limit for a check the image brings, whose numbers the Compose file doesn't know.
    pub(crate) fn image_default_limit() -> Duration {
        Self {
            test: HealthTest::Shell(String::new()),
            interval: None,
            timeout: None,
            retries: None,
            start_period: None,
        }
        .limit()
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
        match self {
            Self::Finished
                if state.running || matches!(state.status.as_str(), "created" | "configured" | "initialized") =>
            {
                Verdict::Waiting
            }
            Self::Finished if state.exit_code == 0 => Verdict::Done,
            Self::Finished => stopped(),
            Self::Healthy if !state.running => stopped(),
            Self::Healthy => match state.health() {
                None => Verdict::Failed("has no health check, so it can't be waited on to be healthy".into()),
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
}

impl State {
    /// The state of the one container `inspect --type container` printed.
    pub(crate) fn parse(json: &str) -> std::result::Result<Self, String> {
        let inspected: Vec<Inspected> = serde_json::from_str(json).map_err(|e| e.to_string())?;

        inspected
            .into_iter()
            .next()
            .map(|i| i.state)
            .ok_or_else(|| "no such container".to_owned())
    }

    fn health(&self) -> Option<&HealthState> {
        self.health.as_ref().or(self.healthcheck.as_ref())
    }

    /// `; last check (exit 1): <output>`, or nothing when no check has run yet.
    pub(crate) fn last_check(&self) -> String {
        let Some(probe) = self.health().and_then(|h| h.log.as_ref()).and_then(|log| log.last()) else {
            return String::new();
        };
        let output = probe.output.trim();
        let output = match output.char_indices().nth(300) {
            Some((at, _)) => format!("{}…", &output[..at]),
            None => output.to_owned(),
        };

        format!("; last check (exit {}): {output}", probe.exit_code)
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
        total += Duration::try_from_secs_f64(number.parse::<f64>().ok()? * scale).ok()?;
        rest = after;
    }

    Some(total)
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
        Health::parse("db", &serde_norway::from_str(yaml).unwrap())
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
        assert_eq!(Healthcheck::image_default_limit(), Duration::from_secs(60 * 4 + 30));
    }

    #[test]
    fn each_engine_gets_the_test_in_a_form_it_runs_as_written() {
        let exec = Health::Check(check(
            "{test: [CMD, sh, -c, 'echo \"it''s up\"'], interval: 2s, timeout: 1500ms, retries: 4, start_period: 0s}",
        ));

        assert_eq!(
            exec.run_args(Runtime::Podman),
            [
                "--health-cmd",
                r#"["CMD","sh","-c","echo \"it's up\""]"#,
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
        assert_eq!(
            shell.run_args(Runtime::Podman),
            ["--health-cmd", r#"["CMD-SHELL","[ -f /ready ]"]"#]
        );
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
        let unchecked = state(r#"{"Status": "running", "Running": true}"#);
        let finished = state(r#"{"Status": "exited", "Running": false, "ExitCode": 0}"#);
        let crashed = state(r#"{"Status": "exited", "Running": false, "ExitCode": 3}"#);

        assert_eq!(Until::Healthy.verdict(&starting), Verdict::Waiting);
        assert_eq!(Until::Healthy.verdict(&healthy), Verdict::Done);
        assert_eq!(
            Until::Healthy.verdict(&unhealthy),
            Verdict::Failed("turned unhealthy; last check (exit 2): refused".into())
        );
        assert!(matches!(Until::Healthy.verdict(&unchecked), Verdict::Failed(m) if m.contains("no health check")));
        assert_eq!(
            Until::Healthy.verdict(&crashed),
            Verdict::Failed("exited with code 3".into())
        );
        assert_eq!(Until::Finished.verdict(&unchecked), Verdict::Waiting);
        assert_eq!(Until::Finished.verdict(&finished), Verdict::Done);
        assert!(matches!(Until::Finished.verdict(&crashed), Verdict::Failed(_)));
        assert!(State::parse("[]").is_err());
    }
}
