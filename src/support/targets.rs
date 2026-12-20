use hub_ops::Containers;

use crate::config::hub::Hub;
use crate::models::Server;

/// Resolves the `{server}` route segment: `local`, or a server's UUID.
pub async fn containers(server: &str, hub: &Hub) -> laravel::Result<(Containers, Option<Server>)> {
    if server == "local" {
        return Ok((Containers::local(), None));
    }

    let server = Server::by_uuid(server).await?.ok_or_else(|| laravel::abort(404))?;

    Ok((server.containers(hub), Some(server)))
}
