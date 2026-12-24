//! What every long operation (deploys, backups, restores, database work) has in common: which
//! hub process runs it, and the heartbeat that says the process still does.
//!
//! The web server and the scheduler are separate processes that share these rows, and
//! `schedule:run` is a new one every minute. So a row from another process says nothing by
//! itself; only a heartbeat that stopped does.

use std::sync::OnceLock;
use std::time::Duration;

use laravel::foundation;
use laravel::task;
use laravel::time::{Timestamp, ToSpan};

/// How often a running operation refreshes its row's `heartbeat_at`.
pub const BEAT: Duration = Duration::from_secs(15);

/// Silent for this long, an operation was cut off. Several missed beats, so a slow database
/// or a paused machine doesn't fail work that is still going.
const SILENT_MINUTES: i64 = 2;

/// Logged on an operation nobody is running any more.
pub const CUT_OFF: &str = "The hub restarted before this finished. Run it again.";

/// Marks the web server's rows. There is only one, so once a new one runs, the rows of an
/// earlier one are dead without waiting for their heartbeat.
const WEB: &str = "web-";

static RUNNER: OnceLock<String> = OnceLock::new();

/// This hub process. Every operation runs inside the process that started it.
pub fn runner() -> &'static str {
    RUNNER.get_or_init(|| {
        let role = match foundation::host() {
            Some(host) if host.is_server() => WEB,
            _ => "cli-",
        };
        format!("{role}{}", laravel::str::random(16))
    })
}

/// Whether nobody runs an unfinished row any more. Rows without a heartbeat, from before there
/// was one, count from their last change.
pub fn is_cut_off(row_runner: Option<&str>, heartbeat_at: Option<Timestamp>, updated_at: Timestamp) -> bool {
    let last_seen = heartbeat_at.unwrap_or(updated_at);

    row_runner.is_some_and(|theirs| is_earlier_web_server(theirs, runner()))
        || last_seen < laravel::now().timestamp() - SILENT_MINUTES.minutes()
}

fn is_earlier_web_server(theirs: &str, ours: &str) -> bool {
    theirs.starts_with(WEB) && ours.starts_with(WEB) && theirs != ours
}

/// Does `work` while calling `beat` right away and then `every` so often. A beat that fails is
/// only logged: the next one may get through.
pub async fn alive<T, F, B>(every: Duration, beat: F, work: impl Future<Output = T>) -> T
where
    F: Fn() -> B,
    B: Future<Output = laravel::Result<()>>,
{
    let beating = async {
        loop {
            if let Err(error) = beat().await {
                tracing::warn!(%error, "A running operation's heartbeat was not saved");
            }
            task::sleep(every).await;
        }
    };

    task::select! {
        done = work => done,
        () = beating => unreachable!("the heartbeat only ends with the work"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_web_server_knows_its_predecessor_is_gone() {
        assert!(is_earlier_web_server("web-old", "web-new"));
        assert!(!is_earlier_web_server("web-new", "web-new"));
        assert!(!is_earlier_web_server("cli-backup", "web-new"));
        assert!(!is_earlier_web_server("web-new", "cli-backup"));
        assert!(!is_earlier_web_server("rows-from-before-roles", "web-new"));
    }
}
