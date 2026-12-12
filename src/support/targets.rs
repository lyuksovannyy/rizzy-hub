use hub_ops::{Podman, Target};

use crate::config::hub::Hub;
use crate::models::Server;

/// Resolves the `{server}` route segment: `local`, or a server's ID.
pub async fn podman(server: &str, hub: &Hub) -> laravel::Result<(Podman, Option<Server>)> {
    if server == "local" {
        return Ok((Podman::local(), None));
    }

    let id: u64 = server.parse().map_err(|_| laravel::abort(404))?;
    let server = Server::find_or_fail(id).await?;

    Ok((Podman::new(Target::Remote(server.ssh(hub))), Some(server)))
}
