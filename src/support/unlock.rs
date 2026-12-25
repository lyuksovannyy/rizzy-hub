//! The second tier. A login lasts weeks and shows the startpage; full access needs an unlock
//! that ends after an idle period, at a hard cap, on Lock, or when the browser drops the
//! session-only unlock cookie.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use laravel::cookie::Cookie;
use laravel::prelude::*;
use tokio::sync::watch;

use crate::config::hub::Hub;

pub const COOKIE: &str = "hub_unlock";

const STARTED: &str = "unlock.started";
const UNTIL: &str = "unlock.until";
const NONCE: &str = "unlock.nonce";

/// Sent by the pages' own polling. Such a request needs the unlock but isn't someone using it.
pub const POLL_HEADER: &str = "x-hub-poll";

/// Flashed when a locked form submit is sent back, so its page opens the unlock dialog.
pub const PROMPT: &str = "unlock.prompt";

/// When each unlock was last used, keyed by nonce. A long-lived connection such as the web
/// terminal can't write the session, and a poll in flight during a click saves the session as it
/// was before that click, so the later of the two counts...
static LIVE: LazyLock<Mutex<HashMap<String, Live>>> = LazyLock::new(Mutex::default);

struct Live {
    active_at: i64,
    locked: watch::Sender<bool>,
}

impl Live {
    fn now() -> Self {
        Self {
            active_at: now_secs(),
            locked: watch::channel(false).0,
        }
    }
}

/// How often a lease looks whether its unlock has run out.
const EXPIRY_CHECK: Duration = Duration::from_secs(5);

/// Why a lease is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// Lock now, or the session was signed out.
    Locked,
    /// The idle limit or the hard cap.
    Expired,
}

/// A long-lived connection's hold on the unlock it was opened under.
pub struct Lease {
    nonce: String,
    started: i64,
    idle_secs: i64,
    max_secs: i64,
    locked: watch::Receiver<bool>,
}

impl Lease {
    pub fn record_activity(&self) {
        if let Some(live) = live().get_mut(&self.nonce) {
            live.active_at = wall_secs();
        }
    }

    /// Idle or past the hard cap, the same rules a page request gets.
    pub fn is_expired(&self) -> bool {
        let now = wall_secs();
        let active_at = live().get(&self.nonce).map_or(0, |live| live.active_at);

        now >= active_at + self.idle_secs || now >= self.started + self.max_secs
    }

    /// Waits until full access ends. Race everything the connection does against this, writes to
    /// the browser too: they wait for as long as it doesn't read.
    pub async fn ended(&self) -> Ended {
        let mut locked = self.locked.clone();
        let mut expiry = tokio::time::interval(EXPIRY_CHECK);

        loop {
            tokio::select! {
                _ = locked.changed() => return Ended::Locked,
                _ = expiry.tick() => if self.is_expired() {
                    return Ended::Expired;
                },
            }
        }
    }
}

/// Starts full access and returns the session-only cookie that must come back with every
/// privileged request.
pub fn grant(session: &Session, hub: &Hub) -> Cookie {
    let now = now_secs();
    let nonce = laravel::str::random(40);

    // Sessions that were dropped without locking leave theirs behind...
    live().retain(|_, live| live.locked.receiver_count() > 0 || now < live.active_at + hub.unlock_max_hours * 3600);

    session.put(STARTED, now);
    session.put(UNTIL, now + hub.unlock_idle_minutes * 60);
    session.put(NONCE, &nonce);

    Cookie::new(COOKIE, nonce)
}

/// The moment full access ends, if it is active for this request.
pub fn active_until(session: &Session, cookie: Option<&str>, hub: &Hub) -> Option<i64> {
    let now = now_secs();
    let nonce: String = session.get(NONCE)?;
    let started: i64 = session.get(STARTED)?;
    let until: i64 = session.get(UNTIL)?;

    let until = live_until(&nonce, hub).map_or(until, |live_until| until.max(live_until));
    let cookie_matches = cookie.is_some_and(|value| value == nonce);
    let alive = now < until && now < started + hub.unlock_max_hours * 3600;

    (cookie_matches && alive).then_some(until.min(started + hub.unlock_max_hours * 3600))
}

/// Whether this request comes with full access, without touching the idle deadline.
pub fn is_active(session: &Session, request: &Request, hub: &Hub) -> bool {
    active_until(session, request.cookie(COOKIE).as_deref(), hub).is_some()
}

/// Pushes the idle deadline forward after a privileged request.
pub fn touch(session: &Session, hub: &Hub) {
    let Some(started) = session.get::<i64>(STARTED) else {
        return;
    };

    let until = (now_secs() + hub.unlock_idle_minutes * 60).min(started + hub.unlock_max_hours * 3600);
    session.put(UNTIL, until);

    if let Some(nonce) = session.get::<String>(NONCE) {
        live().entry(nonce).or_insert_with(Live::now).active_at = now_secs();
    }
}

/// Registers a long-lived connection under this session's unlock. Revoking the unlock tells
/// every lease to close.
pub fn lease(session: &Session, hub: &Hub) -> Option<Lease> {
    let nonce: String = session.get(NONCE)?;
    let started: i64 = session.get(STARTED)?;
    let mut live = live();
    let entry = live.entry(nonce.clone()).or_insert_with(Live::now);

    Some(Lease {
        nonce,
        started,
        idle_secs: hub.unlock_idle_minutes * 60,
        max_secs: hub.unlock_max_hours * 3600,
        locked: entry.locked.subscribe(),
    })
}

/// Ends an unlock that ran out without a privileged request noticing. Answers whether there was
/// one, so the page can make the browser drop what it kept of the unlocked pages.
pub fn expire(session: &Session, cookie: Option<&str>, hub: &Hub) -> bool {
    if session.get::<String>(NONCE).is_none() || active_until(session, cookie, hub).is_some() {
        return false;
    }
    revoke(session);

    true
}

/// Closes what another session holds open once that session was deleted. Takes its stored payload,
/// since a request can't open a session other than its own.
pub fn end_stored(payload: &str) {
    let payload: serde_json::Value = serde_json::from_str(payload).unwrap_or_default();
    if let Some(nonce) = payload["unlock"]["nonce"].as_str() {
        close(nonce);
    }
}

fn close(nonce: &str) {
    if let Some(live) = live().remove(nonce) {
        let _ = live.locked.send(true);
    }
}

pub fn revoke(session: &Session) {
    if let Some(nonce) = session.get::<String>(NONCE) {
        close(&nonce);
    }

    session.forget(STARTED);
    session.forget(UNTIL);
    session.forget(NONCE);
}

/// Where to go after unlocking: the path asked for when it is one of the hub's own, else Home.
pub fn destination(to: Option<&str>) -> &str {
    to.filter(|path| is_local_path(path)).unwrap_or("/")
}

/// A path on this origin. `//host` and `/\host` are other origins to a browser...
fn is_local_path(path: &str) -> bool {
    path.starts_with('/') && !path.starts_with("//") && !path.contains('\\') && !path.chars().any(char::is_control)
}

fn live_until(nonce: &str, hub: &Hub) -> Option<i64> {
    live()
        .get(nonce)
        .map(|live| live.active_at + hub.unlock_idle_minutes * 60)
}

fn live() -> std::sync::MutexGuard<'static, HashMap<String, Live>> {
    LIVE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A lease runs outside any request, where `laravel::now()` isn't available...
fn wall_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() as i64)
}

fn now_secs() -> i64 {
    laravel::now().timestamp().as_second()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deleting_a_session_closes_only_what_it_held_open() {
        let mut held = Vec::new();
        for nonce in ["stored-one", "stored-two"] {
            let (locked, watching) = watch::channel(false);
            live().insert(nonce.to_owned(), Live { active_at: 0, locked });
            held.push(watching);
        }

        end_stored(r#"{"_token":"t","unlock":{"nonce":"stored-one","started":1,"until":2}}"#);
        end_stored("not a session");

        assert!(*held[0].borrow());
        assert!(!*held[1].borrow());
        live().remove("stored-two");
    }
}
