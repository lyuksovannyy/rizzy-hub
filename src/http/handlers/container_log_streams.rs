use std::time::Duration;

use hub_ops::terminal::{self, Log};
use laravel::config::Section;
use laravel::http::sse::{Event, EventStream};
use laravel::prelude::*;
use laravel::task;
use serde_json::json;

use crate::config::hub::Hub;
use crate::http::handlers::container_logs::{LogFilters, TAIL};
use crate::support::machines::Machine;
use crate::support::unlock;

/// How long a browser gets to take the event that says the hub was locked.
const GOODBYE: Duration = Duration::from_secs(2);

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
    let lease = unlock::lease(&session, &hub).ok_or_else(|| laravel::abort(403))?;
    let log = terminal::follow_log(&machine.engine, &name, TAIL, filters.since);

    Ok(EventStream::channel(async move |sender| {
        let mut log = match log {
            Ok(log) => log,
            Err(error) => {
                sender.send(lines(&[error.to_string()])).await?;
                sender.send(closed("failed")).await?;
                return Ok(());
            }
        };
        let follow = async {
            while let Some(read) = log.read().await {
                sender.send(lines(&read)).await?;
            }
            sender.send(closed(outcome(&mut log).await)).await?;
            laravel::Result::Ok(())
        };

        task::select! {
            followed = follow => return followed,
            _ = lease.ended() => {}
        }
        drop(log);
        // A browser that stopped reading doesn't take this either...
        let _ = task::timeout(GOODBYE, sender.send(closed("locked"))).await;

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
