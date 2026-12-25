use laravel::config::Section;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::support::machines::Machine;

/// The page of a shell in a container; `terminal_sockets` carries it.
pub async fn show(hub: Section<Hub>, Params((server, name)): Params<(String, String)>) -> laravel::Result<Page> {
    let machine = Machine::find(&server, &hub).await?;

    Ok(inertia::render("Containers/Terminal", props! { machine, name }))
}
