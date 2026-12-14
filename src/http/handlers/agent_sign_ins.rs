use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::{AgentInstance, Server, Service};
use crate::support::agents;

/// Opens the main T3 Code through a one-time pairing link, which signs this browser in. The
/// others are reached only through the main one.
pub async fn store(hub: Section<Hub>, server: Server) -> laravel::Result<Response> {
    let Some(instance) = AgentInstance::for_server(&server).await? else {
        inertia::flash("error", format!("{} has no T3 Code yet.", server.name))?;
        return Ok(Redirect::back().into_response());
    };
    if !instance.main {
        inertia::flash(
            "error",
            format!("Open the main instance; {} is reached through it.", server.name),
        )?;
        return Ok(Redirect::back().into_response());
    }
    let service = Service::find_or_fail(instance.service_id).await?;

    match agents::sign_in_link(&hub, &service).await? {
        Ok(link) => Ok(inertia::location(link)?.into_response()),
        Err(reason) => {
            inertia::flash("error", reason)?;
            Ok(Redirect::back().into_response())
        }
    }
}
