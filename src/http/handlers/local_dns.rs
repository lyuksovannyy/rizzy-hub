use hub_ops::wireguard::{self, Install};
use laravel::config::Section;
use laravel::inertia::{self, Page, props};
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::json;

use crate::config::hub::Hub;
use crate::models::{Proxy, Server};
use crate::support::proxies;

/// The DNS servers that answer the hub's .internal and LAN names, one per proxy that runs one.
pub async fn index() -> laravel::Result<Page> {
    let mut servers = Vec::new();
    for proxy in Proxy::query().order_by(Proxy::id.asc()).get().await? {
        let server = Server::find_or_fail(proxy.server_id).await?;
        servers.push(json!({
            "proxy": proxy,
            "server": { "uuid": server.uuid, "name": server.name, "wg_address": server.wg_address },
        }));
    }
    let names: Vec<_> = proxies::local_hosts()
        .await?
        .into_iter()
        .map(|(address, hostname)| json!({ "hostname": hostname, "address": address.to_string() }))
        .collect();

    Ok(inertia::render("LocalDns/Index", props! { servers, names }))
}

#[laravel::input]
#[validate(authenticated)]
pub struct DnsSettings {
    #[serde(default)]
    pub dns: bool,
    #[validate(max_length(255))]
    pub dns_upstream: Option<String>,
}

/// Turns CoreDNS next to a proxy on or off. Binding port 53 needs a newer root helper, which
/// is reinstalled first when needed.
pub async fn update(hub: Section<Hub>, mut proxy: Proxy, Valid(form): Valid<DnsSettings>) -> laravel::Result<Redirect> {
    let upstream = form
        .dns_upstream
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .unwrap_or("1.1.1.1 1.0.0.1");
    if upstream
        .split_whitespace()
        .any(|a| a.parse::<std::net::IpAddr>().is_err())
    {
        invalid!(dns_upstream => "List resolver IP addresses separated by spaces, such as 1.1.1.1 9.9.9.9.");
    }

    if form.dns && !proxy.dns {
        let server = Server::find_or_fail(proxy.server_id).await?;
        let ssh = server.ssh(&hub);
        if !wireguard::helper_answers_dns(&ssh).await {
            match wireguard::install(&ssh).await {
                Ok(Install::Installed(_)) => {}
                Ok(Install::NeedsRoot { command, reason }) => {
                    inertia::flash(
                        "error",
                        format!(
                            "The DNS server needs root once to bind port 53. On the server, run:\n{command}\n\nThen turn it on again. ({reason})"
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
    }

    update!(proxy {
        dns: form.dns,
        dns_upstream: upstream,
    })
    .await?;

    match proxies::sync(&hub, &mut proxy).await? {
        Ok(output) => inertia::flash("toast", output)?,
        Err(error) => inertia::flash("error", format!("Saved, but the proxy didn't update: {error}"))?,
    }

    Ok(Redirect::back())
}
