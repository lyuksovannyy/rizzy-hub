use std::time::Duration;

use hub_ops::terminal::{self, Log};
use laravel::config::Section;
use laravel::http::sse::{Event, EventStream};
use laravel::prelude::*;
use laravel::task;
use serde_json::json;

use crate::config::hub::Hub;
use crate::http::handlers::container_logs::LogFilters;
use crate::support::machines::Machine;
use crate::support::unlock;

/// How often the unlock is checked for having run out.
const EXPIRY_CHECK: Duration = Duration::from_secs(5);

/// A container's log as it grows: `lines` events with a list of lines each, then one `closed`
/// event that says why it ended. Reading is not using the hub, so an open log lets the
/// unlock run out and ends with it.
pub async fn show(
    hub: Section<Hub>,
    session: Session,
    Params((server, name)): Params<(String, String)>,
    Query(filters): Query<LogFilters>,
) -> laravel::Result<EventStream> {
    let machine = Machine::find(&server, &hub).await?;
    let mut lease = unlock::lease(&session, &hub).ok_or_else(|| laravel::abort(403))?;
    let log = terminal::follow_log(&machine.engine, &name, filters.tail, filters.since);

    Ok(EventStream::channel(async move |sender| {
        let mut log = match log {
            Ok(log) => log,
            Err(error) => {
                sender.send(lines(&[error.to_string()])).await?;
                sender.send(closed("failed")).await?;
                return Ok(());
            }
        };
        let mut expiry = tokio::time::interval(EXPIRY_CHECK);

        loop {
            task::select! {
                read = log.read() => match read {
                    Some(read) => sender.send(lines(&read)).await?,
                    None => {
                        sender.send(closed(outcome(&mut log).await)).await?;
                        break;
                    }
                },
                _ = lease.locked.changed() => {
                    sender.send(closed("locked")).await?;
                    break;
                }
                _ = expiry.tick() => {
                    if lease.is_expired() {
                        sender.send(closed("locked")).await?;
                        break;
                    }
                }
            }
        }

        Ok(())
    }))
}

/// `ended` when the container stopped, `failed` when its log could not be read; the lines sent
/// before say why.
async fn outcome(log: &mut Log) -> &'static str {
    if log.ended_well().await { "ended" } else { "failed" }
}

fn lines(lines: &[String]) -> Event {
    Event::new("lines", Json(json!(lines)))
}

fn closed(reason: &str) -> Event {
    Event::new("closed", Json(json!(reason)))
}
