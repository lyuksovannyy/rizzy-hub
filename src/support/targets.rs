use hub_ops::{Podman, Target};

use crate::config::hub::Hub;
use crate::models::Server;

/// Resolves the `{server}` route segment: `local`, or a server's UUID.
pub async fn podman(server: &str, hub: &Hub) -> laravel::Result<(Podman, Option<Server>)> {
    if server == "local" {
        return Ok((Podman::local(), None));
    }

    let server = Server::by_uuid(server).await?.ok_or_else(|| laravel::abort(404))?;

    Ok((Podman::new(Target::Remote(server.ssh(hub))), Some(server)))
}
