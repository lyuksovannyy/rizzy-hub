//! What every long operation (deploys, backups, restores, database work) has in common: which
//! hub process runs it, and the heartbeat that says the process still does.
//!
//! The web server and the scheduler are separate processes that share these rows, and
//! `schedule:run` is a new one every minute. So a row from another process says nothing by
//! itself; only a heartbeat that stopped does.

use std::collections::HashSet;
use std::sync::{LazyLock, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use laravel::db::{self, AssertSqlSafe, Builder, Raw};
use laravel::foundation;
use laravel::str::Uuid;
use laravel::task;
use laravel::time::{Timestamp, ToSpan};

use crate::events::{OperationFinished, OperationKind, Outcome};

/// How often a running operation refreshes its row's `heartbeat_at`.
pub const BEAT: Duration = Duration::from_secs(15);

/// Silent for this long, another process's operation was cut off. Several missed beats, so a
/// slow database doesn't fail work that is still going.
const SILENT_MINUTES: i64 = 2;

/// How long whoever hears about a finished operation may take, so a shutdown isn't held up.
const LISTENERS_LIMIT: Duration = Duration::from_secs(30);

const MAX_SUMMARY: usize = 300;

/// Logged on an operation nobody is running any more.
pub const CUT_OFF: &str = "The hub restarted before this finished. Run it again.";

/// Why an operation stopped halfway when its row was given up, or taken over, meanwhile. Only the
/// hub's own log sees it: the row belongs to somebody else by then.
pub const LOST: &str = "It was given up as cut off, so it stopped.";

/// Marks the web server's rows. There is only one, so once a new one runs, the rows of an
/// earlier one are dead without waiting for their heartbeat.
const WEB: &str = "web-";

static PROCESS: OnceLock<String> = OnceLock::new();

/// The runners this process is working for right now.
static RUNNING: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);

/// The runner of a new operation: this hub process, which does all of its work, and a part of
/// its own, so a row that was given up and started again is told apart from the first try.
pub fn runner() -> String {
    format!("{}/{}", process(), laravel::str::random(16))
}

pub(crate) fn process() -> &'static str {
    PROCESS.get_or_init(|| {
        let role = match foundation::host() {
            Some(host) if host.is_server() => WEB,
            _ => "cli-",
        };
        format!("{role}{}", laravel::str::random(16))
    })
}

/// Whether nobody runs an unfinished row any more. This process knows its own, whatever their
/// heartbeat says: after a paused machine wakes up, the next beat takes a moment. Rows without a
/// heartbeat, from before there was one, count from their last change.
pub fn is_cut_off(row_runner: Option<&str>, heartbeat_at: Option<Timestamp>, updated_at: Timestamp) -> bool {
    if row_runner.is_some_and(|theirs| running().contains(theirs)) {
        return false;
    }
    let last_seen = heartbeat_at.unwrap_or(updated_at);

    row_runner.is_some_and(|theirs| is_earlier_web_server(theirs, process()))
        || last_seen < laravel::now().timestamp() - SILENT_MINUTES.minutes()
}

/// Asked by a running operation before every step that changes something: whether `owned`, the
/// query for its row that only matches while the operation has it, still finds it. Never judge
/// that by a heartbeat's row count: MariaDB leaves out rows that already held the same values, so
/// the second beat within a second counts none. A question that didn't get through says nothing,
/// just like a missed beat.
pub async fn still_owned<M>(owned: &Builder<M>) -> Result<(), String> {
    match owned.exists().await {
        Ok(false) => Err(LOST.into()),
        Ok(true) => Ok(()),
        Err(error) => {
            tracing::warn!(%error, "A running operation could not check that it still owns its row");
            Ok(())
        }
    }
}

fn is_earlier_web_server(theirs: &str, ours: &str) -> bool {
    let their_process = theirs.split('/').next().unwrap_or_default();

    theirs.starts_with(WEB) && ours.starts_with(WEB) && their_process != ours
}

fn running() -> MutexGuard<'static, HashSet<String>> {
    RUNNING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Keeps a runner in `RUNNING` until dropped, also when its work panics.
struct Running(String);

impl Running {
    fn new(runner: String) -> Self {
        running().insert(runner.clone());
        Self(runner)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        running().remove(&self.0);
    }
}

/// Does the `work` of the row with this `runner` while calling `beat` right away and then `every`
/// so often. A beat that fails is only logged: the next one may get through.
pub async fn alive<T, F, B>(runner: Option<String>, every: Duration, beat: F, work: impl Future<Output = T>) -> T
where
    F: Fn() -> B,
    B: Future<Output = laravel::Result<()>>,
{
    let _running = runner.map(Running::new);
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

/// Tells the rest of the hub that an operation ended: with an error, or with whatever it left to
/// look at. For the `finish` functions, once the row is final. Nothing a listener does can fail
/// the operation or hold up what comes after it: they hear about it in the background, errors
/// and panics are reported, and a slow one is cut short.
pub(crate) async fn announce(
    kind: OperationKind,
    subject: Option<Uuid>,
    name: &str,
    result: &Result<Vec<String>, String>,
) {
    let (outcome, summary) = match result {
        Ok(left) if left.is_empty() => (Outcome::Succeeded, format!("{name}: {} finished", kind.label())),
        Ok(left) => (
            Outcome::Partial,
            format!("{name}: {} finished, but {}", kind.label(), left.join("; ")),
        ),
        Err(error) => (Outcome::Failed, format!("{name}: {} failed: {error}", kind.label())),
    };

    publish(OperationFinished {
        kind,
        subject,
        outcome,
        summary: one_line(&summary),
    })
    .await;
}

/// `announce` for a deploy that failed and changed nothing. That what ran before still runs matters
/// more than the end of a long reason, so it is never cut off.
pub(crate) async fn announce_undone(kind: OperationKind, subject: Option<Uuid>, name: &str, reason: &str) {
    publish(OperationFinished {
        kind,
        subject,
        outcome: Outcome::Failed,
        summary: undone(&format!("{name}: {} failed: {reason}", kind.label())),
    })
    .await;
}

fn undone(text: &str) -> String {
    const STILL_RUNS: &str = "The version before it still runs.";
    let reason = shortened(text, MAX_SUMMARY - STILL_RUNS.len() - 2);
    let stop = if reason.ends_with(['.', '…', '!', '?']) {
        ""
    } else {
        "."
    };

    format!("{reason}{stop} {STILL_RUNS}")
}

/// `announce` for an operation that someone stopped.
pub(crate) async fn announce_cancelled(kind: OperationKind, subject: Option<Uuid>, name: &str) {
    publish(OperationFinished {
        kind,
        subject,
        outcome: Outcome::Cancelled,
        summary: one_line(&format!("{name}: {} cancelled", kind.label())),
    })
    .await;
}

async fn publish(event: OperationFinished) {
    if task::background(tell(event.clone())).is_ok() {
        return;
    }
    // The hub is shutting down and takes no new background work, but it still waits for the
    // operation that ends here...
    match task::spawn(tell(event)).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => laravel::report(error),
        Err(error) => laravel::report(error),
    }
}

async fn tell(event: OperationFinished) -> laravel::Result<()> {
    task::timeout(LISTENERS_LIMIT, event.dispatch()).await??;

    Ok(())
}

/// A program's error can run over many lines; the operation's log has all of it. The query of a
/// URL is left out, because an S3 address carries its signature there and a summary may be sent
/// to other services.
pub(crate) fn one_line(text: &str) -> String {
    shortened(text, MAX_SUMMARY)
}

/// `line` at `longest` characters: it starts with what was tried and ends with the cause, so the middle goes.
fn without_middle(line: &str, longest: usize) -> String {
    let start = longest / 3;
    let end = line.chars().skip(line.chars().count() - (longest - start - 1));

    line.chars().take(start).chain(['…']).chain(end).collect()
}

fn shortened(text: &str, longest: usize) -> String {
    let words = text.split_whitespace().map(|word| match word.split_once('?') {
        Some((address, _)) if address.contains("://") => address,
        _ => word,
    });
    let line = words.collect::<Vec<_>>().join(" ");
    if line.chars().count() <= longest {
        return line;
    }

    without_middle(&line, longest)
}

/// The end of a failed or cancelled row's log, for `reason`. The byte length decides and characters are cut,
/// so it leaves room for four bytes each: MariaDB answers nothing when asked for more than there is.
pub fn failure(table: &'static str) -> Raw {
    db::raw!(AssertSqlSafe(format!(
        "case when {table}.status in ('failed', 'cancelled') then \
         case when length({table}.log) > 2000 then substr({table}.log, -500) else {table}.log end end"
    )))
}

/// Why an operation failed, in one line: what its log ends with.
pub fn reason(end_of_log: Option<&str>) -> Option<String> {
    const LONGEST: usize = 240;
    let end = end_of_log?.trim();
    let error = match end.rsplit_once("✗ ") {
        Some((_, error)) => error,
        None => end.lines().next_back()?,
    };
    let line = error.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        return None;
    }
    if line.chars().count() <= LONGEST {
        return Some(line);
    }

    Some(without_middle(&line, LONGEST))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reason_is_the_error_a_log_ends_with() {
        assert_eq!(
            reason(Some("▸ Pull\n\n✗ podman failed:\n  no such image\n")).as_deref(),
            Some("podman failed: no such image")
        );
        assert_eq!(reason(Some("▸ Pull\ntimed out\n")).as_deref(), Some("timed out"));
        assert_eq!(reason(Some(" \n")), None);
        assert_eq!(reason(None), None);
        assert_eq!(reason(Some(&"ж".repeat(500))).unwrap().chars().count(), 240);
        let long = format!("Error: copying {}: toomanyrequests", "layer ".repeat(80));
        let cut = reason(Some(&long)).unwrap();
        assert!(cut.starts_with("Error: copying") && cut.ends_with(": toomanyrequests"));
    }

    #[test]
    fn a_summary_is_one_short_line() {
        assert_eq!(
            one_line("Wiki: deploy failed:\n  no such image\n"),
            "Wiki: deploy failed: no such image"
        );
        assert_eq!(
            one_line("could not reach http://s3.lan/a/b?X-Amz-Signature=1f: timed out"),
            "could not reach http://s3.lan/a/b timed out"
        );
        let long = one_line(&format!("Wiki: deploy failed: {}address in use", "tried ".repeat(100)));
        assert_eq!(long.chars().count(), MAX_SUMMARY);
        assert!(long.starts_with("Wiki: deploy failed") && long.ends_with("address in use"));
    }

    #[test]
    fn a_deploy_that_was_undone_always_says_that_the_old_version_runs() {
        assert_eq!(
            undone("Wiki: deploy failed: no such image"),
            "Wiki: deploy failed: no such image. The version before it still runs."
        );
        let long = undone(&"ж".repeat(1000));
        assert!(long.ends_with("ж. The version before it still runs."), "{long}");
        assert!(long.chars().count() <= MAX_SUMMARY);
    }

    #[test]
    fn only_the_web_server_knows_its_predecessor_is_gone() {
        assert!(is_earlier_web_server("web-old", "web-new"));
        assert!(is_earlier_web_server("web-old/1", "web-new"));
        assert!(!is_earlier_web_server("web-new/1", "web-new"));
        assert!(!is_earlier_web_server("cli-backup/1", "web-new"));
        assert!(!is_earlier_web_server("web-new/1", "cli-backup"));
        assert!(!is_earlier_web_server("rows-from-before-roles", "web-new"));
    }
}
