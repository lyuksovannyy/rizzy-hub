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
    let (podman, _) = targets::podman(&server, &hub).await?;
    let servers: Vec<_> = Server::query()
        .order_by(Server::name.asc())
        .get()
        .await?
        .into_iter()
        .map(|s| json!({ "id": s.id.to_string(), "name": s.name }))
        .collect();

    let (containers, error) = match podman.containers().await {
        Ok(containers) => (containers, None),
        Err(error) => (Vec::new(), Some(error.to_string())),
    };

    Ok(inertia::render(
        "Containers/Index",
        props! { server, servers, containers, error },
    ))
}
