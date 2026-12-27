//! The hours of the night in which the hub does work of its own.

use std::ops::Range;

use laravel::time::tz::TimeZone;
use laravel::time::{Timestamp, ToSpan, ZonedDateTime};

/// How long after its hour such work may still start. A hub that was down all night skips that
/// night rather than stopping services in the middle of the day.
pub const WINDOW_HOURS: i64 = 4;

/// The window that opened last: today at `hour` (local to `tz`) once that has passed, otherwise
/// yesterday at `hour`. It may be over already.
pub fn window(hour: i64, now: &ZonedDateTime, tz: &TimeZone) -> Option<Range<Timestamp>> {
    let local = now.with_time_zone(tz.clone());
    let hour = i8::try_from(hour.clamp(0, 23)).ok()?;
    let today = local.date().at(hour, 0, 0, 0).to_zoned_datetime(tz.clone()).ok()?;
    let start = if today > local {
        today.checked_sub(1.day()).ok()?
    } else {
        today
    }
    .timestamp();

    Some(start..start + WINDOW_HOURS.hours())
}
