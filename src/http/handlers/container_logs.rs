use laravel::config::Section;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::support::machines::Machine;

/// The older lines a log starts with, however far back it may go. The browser keeps five times as many.
pub const TAIL: u32 = 2000;

#[laravel::query]
pub struct LogFilters {
    /// Seconds back from now.
    #[validate(min_value(1), max_value(31_536_000))]
    pub since: Option<u32>,
}

/// The page only names the container; `container_log_streams` sends what it prints.
pub async fn show(
    hub: Section<Hub>,
    Params((server, name)): Params<(String, String)>,
    Query(filters): Query<LogFilters>,
) -> laravel::Result<Page> {
    let machine = Machine::find(&server, &hub).await?;

    Ok(inertia::render(
        "Containers/Logs",
        props! { machine, name, tail => TAIL, since => filters.since },
    ))
}
