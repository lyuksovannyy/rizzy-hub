use laravel::config::Section;
use laravel::inertia::{self, Page, Props};
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::support::displays::Displays;
use crate::support::machines::{self, Machine, Owners};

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
    let props = named(machine, name)
        .await?
        .with("tail", TAIL)
        .with("since", filters.since);

    Ok(inertia::render("Containers/Logs", props))
}

/// The props that name a container on a page of its own. What the hub deployed is known from its
/// Compose file; any other container's machine is asked once the page is there, as it may take
/// its time or not answer at all.
pub async fn named(machine: Machine, name: String) -> laravel::Result<Props> {
    let displays = Displays::load().await?;
    let owner = Owners::load(&displays).await?.named(&name);
    let mut props = Props::new()
        .with("machine", &machine)
        .with("name", &name)
        .with("owner", owner);
    match displays.named(&name) {
        Some(display) => props.insert("display", display),
        None => props.insert(
            "display",
            inertia::defer(async move || {
                let found = machines::answer(machine.engine.detail(&name)).await;
                found
                    .ok()
                    .map(|container| displays.of(&container.name, &container.image, &container.labels))
            }),
        ),
    };

    Ok(props)
}
