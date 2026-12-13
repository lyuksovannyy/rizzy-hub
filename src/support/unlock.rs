//! The second tier. A login lasts weeks and shows the startpage; full access needs an unlock
//! that ends after an idle period, at a hard cap, on Lock, or when the browser drops the
//! session-only unlock cookie.

use laravel::cookie::Cookie;
use laravel::prelude::*;

use crate::config::hub::Hub;

pub const COOKIE: &str = "hub_unlock";

const STARTED: &str = "unlock.started";
const UNTIL: &str = "unlock.until";
const NONCE: &str = "unlock.nonce";
const INTENDED: &str = "unlock.intended";

/// Starts full access and returns the session-only cookie that must come back with every
/// privileged request.
pub fn grant(session: &Session, hub: &Hub) -> Cookie {
    let now = now_secs();
    let nonce = laravel::str::random(40);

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

    let cookie_matches = cookie.is_some_and(|value| value == nonce);
    let alive = now < until && now < started + hub.unlock_max_hours * 3600;

    (cookie_matches && alive).then_some(until.min(started + hub.unlock_max_hours * 3600))
}

/// Seconds until the unlock's hard cap. A long-lived connection such as the web terminal never
/// touches the idle deadline, so it ends at the cap instead.
pub fn seconds_left(session: &Session, hub: &Hub) -> Option<u64> {
    let started: i64 = session.get(STARTED)?;

    u64::try_from(started + hub.unlock_max_hours * 3600 - now_secs()).ok()
}

/// Pushes the idle deadline forward after a privileged request.
pub fn touch(session: &Session, hub: &Hub) {
    let Some(started) = session.get::<i64>(STARTED) else {
        return;
    };

    let until = (now_secs() + hub.unlock_idle_minutes * 60).min(started + hub.unlock_max_hours * 3600);
    session.put(UNTIL, until);
}

pub fn revoke(session: &Session) {
    session.forget(STARTED);
    session.forget(UNTIL);
    session.forget(NONCE);
}

pub fn remember_intended(session: &Session, url: String) {
    session.put(INTENDED, url);
}

pub fn take_intended(session: &Session) -> String {
    session.pull::<String>(INTENDED).unwrap_or_else(|| "/".to_owned())
}

fn now_secs() -> i64 {
    laravel::now().timestamp().as_second()
}
