use laravel::config::Section;
use laravel::inertia::{self, Page, Props};
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::http::handlers::volume_files::about;
use crate::support::machines::Machine;

/// The page of a shell on a volume; `terminal_sockets` carries it.
pub async fn show(hub: Section<Hub>, Params((server, volume)): Params<(String, String)>) -> laravel::Result<Page> {
    let machine = Machine::find(&server, &hub).await?;
    let props = Props::new().with("machine", &machine).with("volume", &volume).with(
        "warnings",
        inertia::defer(async move || about(&machine, &volume).await.map(|about| about.warnings)),
    );

    Ok(inertia::render("Containers/VolumeTerminal", props))
}
