use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;

use crate::models::Server;

#[laravel::input]
#[validate(authenticated)]
pub struct GatewayForm {
    #[validate(
        max_length(255),
        regex(r"^[A-Za-z0-9\[][A-Za-z0-9.:\[\]-]*$")
            .message("Enter an address or a DDNS name with an optional port, like home.example.net:51820.")
    )]
    pub endpoint: Option<String>,
}

/// Makes this server the network's single gateway: the one with an open UDP port that every
/// other server dials.
pub async fn update(mut server: Server, Valid(form): Valid<GatewayForm>) -> laravel::Result<Redirect> {
    let endpoint = form.endpoint.filter(|endpoint| !endpoint.trim().is_empty());
    if server.local && endpoint.is_none() {
        inertia::flash(
            "error",
            "The hub reaches this machine at an internal address. Enter the public address or DDNS name other servers dial.",
        )?;
        return Ok(Redirect::back());
    }
    if let Err(error) = hub_ops::wireguard::endpoint(endpoint.as_deref().unwrap_or(&server.host)) {
        inertia::flash("error", error.to_string())?;
        return Ok(Redirect::back());
    }

    Server::query()
        .filter(Server::id.ne(server.id))
        .update()
        .wg_gateway(false)
        .await?;
    update!(server {
        wg_gateway: true,
        wg_endpoint: endpoint,
    })
    .await?;

    inertia::flash(
        "toast",
        format!(
            "{} is the gateway. Open UDP port {} to it, then sync the network.",
            server.name,
            hub_ops::wireguard::LISTEN_PORT
        ),
    )?;

    Ok(Redirect::back())
}
