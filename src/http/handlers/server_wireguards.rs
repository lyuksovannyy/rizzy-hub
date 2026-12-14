use hub_ops::wireguard::{self, Install};
use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::http::handlers::server_checks;
use crate::models::Server;
use crate::support::{agents, network};

/// Connects a server to the hub's WireGuard network: installs the root helper if it's missing,
/// pushes the server's config, then updates the other side of the tunnel.
pub async fn store(hub: Section<Hub>, mut server: Server) -> laravel::Result<Redirect> {
    let Some(gateway) = network::gateway().await? else {
        inertia::flash("error", "Choose a gateway on the Servers page first.")?;
        return Ok(Redirect::back());
    };

    let ssh = server.ssh(&hub);
    if !wireguard::is_installed(&ssh).await {
        match wireguard::install(&ssh).await {
            Ok(Install::Installed(_)) => {}
            Ok(Install::NeedsRoot { command, reason }) => {
                inertia::flash(
                    "error",
                    format!(
                        "WireGuard needs root once. On the server, run:\n{command}\n\nThen click Connect WireGuard again. ({reason})"
                    ),
                )?;
                return Ok(Redirect::back());
            }
            Err(error) => {
                inertia::flash("error", error.to_string())?;
                return Ok(Redirect::back());
            }
        }
    }

    network::assign(&hub, &mut server).await?;
    let gateway = if gateway.id == server.id {
        server.clone()
    } else {
        gateway
    };

    let mut report = vec![match network::apply(&hub, &server, &gateway).await {
        Ok(output) => format!("{}: {output}", server.name),
        Err(error) => {
            inertia::flash("error", format!("{}: {error}", server.name))?;
            return Ok(Redirect::back());
        }
    }];

    if server.id == gateway.id {
        report.extend(network::sync(&hub).await?.into_iter().skip(1));
    } else {
        report.push(match network::apply(&hub, &gateway, &gateway).await {
            Ok(output) => format!("{} (gateway): {output}", gateway.name),
            Err(error) => format!("{} (gateway): {error}", gateway.name),
        });
    }
    report.extend(agents::joined(&hub, &server).await?);
    inertia::flash("toast", report.join("\n"))?;

    server_checks::store(hub, server).await
}
