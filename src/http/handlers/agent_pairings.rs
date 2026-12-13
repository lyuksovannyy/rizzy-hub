use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::support::agents;

/// Links the main instance to every instance it isn't linked to yet.
pub async fn store(hub: Section<Hub>) -> laravel::Result<Redirect> {
    agents::pair_later(Hub::clone(&hub))?;
    inertia::flash(
        "toast",
        "Linking T3 Code instances. Reload in a minute to see how it went.",
    )?;

    Ok(Redirect::back())
}
