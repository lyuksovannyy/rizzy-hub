//! Read-only stats for the machine the hub runs on, straight from /proc.

use serde::Serialize;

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

    #[tokio::test]
    async fn stats_read_this_machine() {
        let stats = stats().await;

        assert!(stats.memory_total_bytes > 0);
        assert!(stats.cpus >= 1);
    }
}
