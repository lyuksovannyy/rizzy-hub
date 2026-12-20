use laravel::config::Section;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde_json::json;

use crate::config::hub::Hub;
use crate::models::Server;
use crate::support::targets;

#[laravel::query]
pub struct ContainerFilters {
    pub server: Option<String>,
}

pub async fn index(hub: Section<Hub>, Query(filters): Query<ContainerFilters>) -> laravel::Result<Page> {
    let server = filters.server.unwrap_or_else(|| "local".to_owned());
    let (engine, _) = targets::containers(&server, &hub).await?;
    // The hub's own machine is the "local" tab, so its server row isn't listed a second time.
    let servers: Vec<_> = Server::placeable()
        .await?
        .into_iter()
        .map(|s| json!({ "id": s.uuid, "name": s.name }))
        .collect();

    let (containers, error) = match engine.containers().await {
        Ok(containers) => (containers, None),
        Err(error) => (Vec::new(), Some(error.to_string())),
    };

    Ok(inertia::render(
        "Containers/Index",
        props! { server, servers, containers, error },
    ))
}
