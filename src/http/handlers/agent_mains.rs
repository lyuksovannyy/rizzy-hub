use laravel::config::Section;
use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::{AgentInstance, Server};
use crate::support::agents;

/// Makes this server's T3 Code the main instance and links it to every other one.
pub async fn update(hub: Section<Hub>, server: Server) -> laravel::Result<Redirect> {
    let Some(mut chosen) = AgentInstance::for_server(&server).await? else {
        inertia::flash("error", format!("{} has no T3 Code yet.", server.name))?;
        return Ok(Redirect::back());
    };

    for mut instance in AgentInstance::query()
        .filter(AgentInstance::main.eq(true))
        .get()
        .await?
    {
        update!(instance { main: false }).await?;
    }
    update!(chosen { main: true }).await?;
    agents::pair_later(Hub::clone(&hub))?;
    inertia::flash(
        "toast",
        format!("{} is the main instance now. Linking the others…", server.name),
    )?;

    Ok(Redirect::back())
}
