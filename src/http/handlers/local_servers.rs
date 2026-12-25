use laravel::config::Section;
use laravel::inertia;
use laravel::model::{create, update};
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::Server;
use crate::support::network;

#[laravel::input]
#[validate(authenticated)]
pub struct LocalServerForm {
    /// The account on the hub's machine that runs Podman; inside a container the hub can't
    /// tell which one that is.
    #[validate(
        required,
        max_length(32),
        regex("^[a-z_][a-z0-9_-]*$")
            .message("Enter the Linux account name, like rizzy: small letters, digits, dashes and underscores."),
        label = "user"
    )]
    pub username: String,
}

/// Adds the machine the hub runs on as a server, so it gets SSH access, a permanent WireGuard
/// address, a proxy, Garage and everything else a server gets. Services with no server keep
/// running on it through the local Podman.
pub async fn store(hub: Section<Hub>, Valid(form): Valid<LocalServerForm>) -> laravel::Result<Redirect> {
    if let Some(server) = Server::this_machine().await? {
        inertia::flash("error", "This machine is already a server.")?;
        return Ok(redirect!(super::servers::show, &server));
    }

    let hostname = hub_ops::host::hostname().await;
    let name = if hostname.is_empty() { "hub" } else { hostname.as_str() };
    let mut server = create!(Server {
        name,
        host: hub_ops::host::ssh_address(),
        port: 22,
        username: &form.username,
        public_key: "",
        local: true,
    })
    .await?;

    let public_key = hub_ops::generate_key(&Server::key_path(&hub, server.id))
        .await
        .map_err(|error| laravel::Error::msg(error.to_string()))?;
    update!(server { public_key }).await?;
    network::assign(&hub, &mut server).await?;

    Ok(redirect!(super::servers::show, &server))
}
