use laravel::config::Section;
use laravel::inertia::{self, Page, Props};
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::http::handlers::volume_files::about;
use crate::support::displays::Displays;
use crate::support::machines::{Machine, Owners};

/// The page of a shell on a volume; `terminal_sockets` carries it.
pub async fn show(hub: Section<Hub>, Params((server, volume)): Params<(String, String)>) -> laravel::Result<Page> {
    let machine = Machine::find(&server, &hub).await?;
    let owner = Owners::load(&Displays::load().await?).await?.named(&volume);
    let props = Props::new()
        .with("machine", &machine)
        .with("volume", &volume)
        .with("owner", owner)
        .with(
            "warnings",
            inertia::defer(async move || about(&machine, &volume).await.map(|about| about.warnings)),
        );

    Ok(inertia::render("Containers/VolumeTerminal", props))
}
