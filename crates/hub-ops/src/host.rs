//! How machines are doing: live stats for the one the hub runs on, straight from /proc, and a
//! sample of any machine and its containers, taken by one fixed script.

use std::collections::BTreeMap;
use std::process::Stdio;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::{Containers, OpsError, Result, Target};

const SAMPLE_SCRIPT: &str = include_str!("../scripts/sample.sh");
/// Longer than the script gives a hanging engine, so that is not taken for a dead machine.
const SAMPLE_TIMEOUT: Duration = Duration::from_secs(60);

/// What one machine was doing at one moment. A figure the machine didn't give is `None`.
#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    /// How busy all cores together were over a second, 0 to 100.
    pub cpu_percent: Option<i64>,
    pub memory: Option<Usage>,
    /// The fuller of the system disk and the one the engine keeps its images and volumes on.
    pub disk: Option<Usage>,
    /// Every container, or why the engine could not be asked.
    pub containers: std::result::Result<Vec<ContainerSample>, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage {
    pub used_bytes: i64,
    pub total_bytes: i64,
}

impl Usage {
    pub fn percent(self) -> i64 {
        if self.total_bytes <= 0 {
            return 0;
        }

        (self.used_bytes as f64 / self.total_bytes as f64 * 100.0).round() as i64
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ContainerSample {
    pub name: String,
    /// The engine's word: `running`, `exited`, `created`, `paused`, `restarting`...
    pub state: String,
    pub exit_code: i64,
    pub restart_policy: String,
    pub restarts: i64,
    /// Its own health check fails.
    pub unhealthy: bool,
    /// The service it belongs to, by `app_name`.
    pub stack: Option<String>,
    /// The managed database it is, by container name.
    pub database: Option<String>,
    /// The engine listed it but told no more, so whose it is and whether it should run is unknown.
    #[serde(default)]
    pub uninspected: bool,
    /// It can't stay up, by its restarts since the look before. Filled in by whoever compares the
    /// two: Podman never says `restarting`, only `running` and `stopped` in turn.
    #[serde(default)]
    pub keeps_restarting: bool,
}

impl ContainerSample {
    pub fn is_running(&self) -> bool {
        self.state == "running"
    }

    /// Whether it was told to stay up: the engine starts it again when it ends, or would have.
    pub fn should_run(&self) -> bool {
        match self.restart_policy.as_str() {
            "always" | "unless-stopped" => true,
            "on-failure" => self.exit_code != 0,
            _ => false,
        }
    }
}

/// Samples a machine in one go: one SSH connection, one script. An error means that the machine
/// itself could not be reached; an engine that doesn't answer is part of the sample.
pub async fn sample(engine: &Containers) -> Result<Sample> {
    let program = engine.command_name();
    let args = [program.as_ref(), engine.runtime().storage_template()];
    let report = match engine.target() {
        Target::Remote(ssh) => ssh.run_script_with(SAMPLE_SCRIPT, &args, SAMPLE_TIMEOUT).await?,
        Target::Local => run_here(SAMPLE_SCRIPT, &args).await?,
    };

    Ok(parse_sample(&report))
}

async fn run_here(script: &str, args: &[&str]) -> Result<String> {
    let mut child = Command::new("sh")
        .args(["-s", "--"])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|source| OpsError::Spawn {
            program: "sh".into(),
            source,
        })?;
    let mut stdin = child.stdin.take().expect("stdin is piped");
    stdin.write_all(script.as_bytes()).await?;
    drop(stdin);

    let output = tokio::time::timeout(SAMPLE_TIMEOUT, child.wait_with_output())
        .await
        .map_err(|_| OpsError::TimedOut { program: "sh".into() })??;

    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn parse_sample(report: &str) -> Sample {
    let mut cpu = Vec::new();
    let mut memory = None;
    let mut disk: Option<Usage> = None;
    let mut engine = Err("it gave no answer".to_owned());
    let mut containers: Vec<ContainerSample> = Vec::new();
    let mut inspected = BTreeMap::new();

    for line in report.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields.as_slice() {
            ["cpu", total, idle] => cpu.push((number(total), number(idle))),
            ["memory", total, available] => {
                let total_bytes = number(total);
                memory = (total_bytes > 0).then(|| Usage {
                    used_bytes: total_bytes - number(available),
                    total_bytes,
                });
            }
            // Used plus available, as `df` counts its percentage: what is kept for root is no use...
            ["disk", used, available, _mount] => {
                let used_bytes = number(used);
                let usage = Usage {
                    used_bytes,
                    total_bytes: used_bytes + number(available),
                };
                if usage.total_bytes > 0 && disk.is_none_or(|fullest| usage.percent() > fullest.percent()) {
                    disk = Some(usage);
                }
            }
            ["engine", "ok"] => engine = Ok(()),
            ["engine", "error", why] => engine = Err(why.trim().to_owned()),
            ["ps", names, state, status] => containers.push(ContainerSample {
                name: (*names).to_owned(),
                state: state.to_ascii_lowercase(),
                unhealthy: status.contains("(unhealthy)"),
                ..ContainerSample::default()
            }),
            ["inspect", name, exit_code, policy, restarts, stack, database] => {
                // Docker's `inspect` puts a slash in front of the name, its `ps` doesn't.
                inspected.insert(
                    name.trim_start_matches('/').to_owned(),
                    (
                        number(exit_code),
                        (*policy).to_owned(),
                        number(restarts),
                        label(stack),
                        label(database),
                    ),
                );
            }
            _ => {}
        }
    }

    // Without a word about any of them the list is worth nothing: every service would seem to have
    // lost its containers.
    if engine.is_ok() && inspected.is_empty() && !containers.is_empty() {
        engine = Err("it listed the containers, but did not say more about them in time".to_owned());
    }
    for container in &mut containers {
        let Some((exit_code, policy, restarts, stack, database)) = inspected.remove(&container.name) else {
            container.uninspected = true;
            continue;
        };
        container.exit_code = exit_code;
        container.restart_policy = policy;
        container.restarts = restarts;
        container.stack = stack;
        container.database = database;
    }

    Sample {
        cpu_percent: match cpu.as_slice() {
            [(total, idle), .., (later_total, later_idle)] if later_total > total => {
                let (all, idle) = (later_total - total, later_idle - idle);
                Some(((all - idle) as f64 / all as f64 * 100.0).round().clamp(0.0, 100.0) as i64)
            }
            _ => None,
        },
        memory,
        disk,
        containers: engine.map(|()| containers),
    }
}

fn number(field: &str) -> i64 {
    field.trim().parse().unwrap_or_default()
}

/// Podman's template prints nothing for a label that isn't there, some versions `<no value>`.
fn label(field: &str) -> Option<String> {
    let value = field.trim();

    (!value.is_empty() && value != "<no value>").then(|| value.to_owned())
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct HostStats {
    pub hostname: String,
    pub uptime_secs: u64,
    pub load: [f64; 3],
    pub cpus: usize,
    pub memory_total_bytes: u64,
    pub memory_available_bytes: u64,
    pub disk_total_bytes: u64,
    pub disk_available_bytes: u64,
}

/// How the hub reaches the machine it runs on over SSH: from inside a Podman container the
/// host is `host.containers.internal`, otherwise plain loopback.
pub fn ssh_address() -> &'static str {
    let in_container = ["/run/.containerenv", "/.dockerenv"]
        .iter()
        .any(|path| std::path::Path::new(path).exists());

    if in_container {
        "host.containers.internal"
    } else {
        "127.0.0.1"
    }
}

pub async fn hostname() -> String {
    tokio::fs::read_to_string("/proc/sys/kernel/hostname")
        .await
        .unwrap_or_default()
        .trim()
        .to_owned()
}

pub async fn stats() -> HostStats {
    let read = |path: &'static str| async move { tokio::fs::read_to_string(path).await.unwrap_or_default() };

    let (hostname, uptime, loadavg, meminfo) = tokio::join!(
        read("/proc/sys/kernel/hostname"),
        read("/proc/uptime"),
        read("/proc/loadavg"),
        read("/proc/meminfo"),
    );

    let mut stats = HostStats {
        hostname: hostname.trim().to_owned(),
        uptime_secs: first_number(&uptime) as u64,
        cpus: std::thread::available_parallelism().map(usize::from).unwrap_or(1),
        memory_total_bytes: meminfo_kb(&meminfo, "MemTotal:") * 1024,
        memory_available_bytes: meminfo_kb(&meminfo, "MemAvailable:") * 1024,
        ..HostStats::default()
    };

    for (slot, value) in stats.load.iter_mut().zip(loadavg.split_whitespace()) {
        *slot = value.parse().unwrap_or_default();
    }

    // statvfs field widths differ between platforms...
    #[allow(clippy::unnecessary_cast)]
    if let Ok(fs) = nix::sys::statvfs::statvfs("/") {
        let fragment = fs.fragment_size() as u64;
        stats.disk_total_bytes = fs.blocks() as u64 * fragment;
        stats.disk_available_bytes = fs.blocks_available() as u64 * fragment;
    }

    stats
}

fn first_number(text: &str) -> f64 {
    text.split_whitespace()
        .next()
        .and_then(|v| v.parse().ok())
        .unwrap_or_default()
}

fn meminfo_kb(meminfo: &str, key: &str) -> u64 {
    meminfo
        .lines()
        .find_map(|line| line.strip_prefix(key))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|v| v.parse().ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_meminfo_values() {
        let meminfo = "MemTotal:       16303428 kB\nMemFree:  1 kB\nMemAvailable:   9000000 kB\n";

        assert_eq!(meminfo_kb(meminfo, "MemTotal:"), 16303428);
        assert_eq!(meminfo_kb(meminfo, "MemAvailable:"), 9000000);
        assert_eq!(meminfo_kb(meminfo, "Nope:"), 0);
    }

    /// Taken from Podman 6.2; the disk lines are made up to differ.
    const PODMAN: &str = "cpu\t1000\t600\n\
        memory\t32734887936\t7982743552\n\
        disk\t500\t500\t/\n\
        disk\t930\t70\t/var/lib/containers\n\
        engine\tok\n\
        ps\twiki-ab12-web\trunning\tUp 6 seconds (unhealthy)\n\
        ps\twiki-ab12-db\texited\tExited (137) 6 seconds ago\n\
        ps\tjob\texited\tExited (0) 6 seconds ago\n\
        ps\tgone\trunning\tUp Less than a second\n\
        inspect\twiki-ab12-web\t0\talways\t0\twiki-ab12\t\n\
        inspect\twiki-ab12-db\t137\talways\t6\t\twiki-ab12-db\n\
        inspect\tjob\t0\tno\t0\t\t\n\
        cpu\t1100\t625\n";

    #[test]
    fn a_sample_has_figures_and_every_container() {
        let sample = parse_sample(PODMAN);

        assert_eq!(sample.cpu_percent, Some(75));
        assert_eq!(sample.memory.unwrap().percent(), 76);
        assert_eq!(sample.disk.unwrap().percent(), 93);
        let containers = sample.containers.unwrap();
        let [web, db, job, gone] = containers.as_slice() else {
            panic!("{containers:?}")
        };
        assert!(web.is_running() && web.unhealthy && web.should_run());
        assert_eq!(web.stack.as_deref(), Some("wiki-ab12"));
        assert!(!db.is_running() && db.should_run());
        assert_eq!(
            (db.exit_code, db.restarts, db.database.as_deref()),
            (137, 6, Some("wiki-ab12-db"))
        );
        assert!(!job.should_run());
        // Removed between the two commands: known only by its state.
        assert!(gone.is_running() && gone.uninspected);
        assert!(!web.uninspected && !job.uninspected);
    }

    #[test]
    fn a_list_the_engine_said_nothing_more_about_is_no_list() {
        let sample = parse_sample("engine\tok\nps\tweb\trunning\tUp 2 days\n");
        assert!(sample.containers.unwrap_err().contains("did not say more"));

        assert_eq!(parse_sample("engine\tok\n").containers, Ok(vec![]));
    }

    /// Taken from Docker 29.10.
    #[test]
    fn docker_puts_a_slash_before_inspected_names() {
        let sample = parse_sample(
            "engine\tok\n\
             ps\tweb\tcreated\tCreated\n\
             inspect\t/web\t128\tunless-stopped\t0\tblog\t<no value>\n",
        );

        let web = &sample.containers.unwrap()[0];
        assert!(web.should_run() && !web.is_running());
        assert_eq!(web.stack.as_deref(), Some("blog"));
        assert_eq!(web.database, None);
    }

    #[test]
    fn a_machine_whose_engine_fails_still_has_figures() {
        let sample = parse_sample("cpu\t1\t1\nmemory\t100\t50\nengine\terror\tpermission denied \n");

        assert_eq!(sample.cpu_percent, None);
        assert_eq!(sample.memory.unwrap().percent(), 50);
        assert_eq!(sample.disk, None);
        assert_eq!(sample.containers, Err("permission denied".to_owned()));
        assert!(parse_sample("").containers.is_err());
    }

    #[tokio::test]
    async fn stats_read_this_machine() {
        let stats = stats().await;

        assert!(stats.memory_total_bytes > 0);
        assert!(stats.cpus >= 1);
    }
}
