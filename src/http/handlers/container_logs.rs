use laravel::config::Section;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::support::targets;

#[laravel::query]
pub struct LogFilters {
    #[default = 300]
    #[validate(min_value(10), max_value(5000))]
    pub tail: u32,
}

pub async fn show(
    hub: Section<Hub>,
    Params((server, name)): Params<(String, String)>,
    Query(filters): Query<LogFilters>,
) -> laravel::Result<Page> {
    let (containers, machine) = targets::containers(&server, &hub).await?;
    let server_name = machine.map_or_else(|| "This machine".to_owned(), |machine| machine.name);

    let (logs, error) = match containers.logs(&name, filters.tail).await {
        Ok(logs) => (logs, None),
        Err(error) => (String::new(), Some(error.to_string())),
    };

    Ok(inertia::render(
        "Containers/Logs",
        props! { server, server_name, name, logs, error, tail => filters.tail },
    ))
}
