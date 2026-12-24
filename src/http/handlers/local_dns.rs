use hub_ops::proxy::Scope;
use hub_ops::wireguard::{self, Install};
use laravel::config::Section;
use laravel::inertia::{self, Page, props};
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::json;

use crate::config::hub::Hub;
use crate::models::{Proxy, Server, ServiceDomain};
use crate::support::proxies;

/// The DNS servers that answer the hub's .internal and LAN names, one per proxy that runs one,
/// and the names themselves. Every server answers every name; the proxy listed serves it.
pub async fn index() -> laravel::Result<Page> {
    let (mut servers, mut names) = (Vec::new(), Vec::new());
    for proxy in Proxy::query()
        .with(Proxy::server)
        .order_by(Proxy::id.asc())
        .get()
        .await?
    {
        let server = &proxy.server;
        for domain in ServiceDomain::query()
            .with(ServiceDomain::service)
            .filter(ServiceDomain::proxy_id.eq(proxy.id))
            .filter(ServiceDomain::scope.is_in(["lan", "internal"]))
            .order_by(ServiceDomain::hostname.asc())
            .get()
            .await?
        {
            let address = match domain.scope_kind() {
                Scope::Lan => proxy.lan_ip(),
                _ => server.wireguard_ip(),
            };
            // The same name on another port is one answer.
            let seen = |name: &serde_json::Value| {
                name["hostname"] == domain.hostname.as_str() && name["server"]["uuid"] == server.uuid.to_string()
            };
            if let Some(address) = address
                && !names.iter().any(seen)
            {
                names.push(json!({
                    "hostname": domain.hostname,
                    "address": address.to_string(),
                    "scope": domain.scope,
                    "server": { "uuid": server.uuid, "name": server.name },
                    "service": domain.service.as_ref().map(|s| json!({ "uuid": s.uuid, "name": s.name })),
                }));
            }
        }
        servers.push(json!({
            "uuid": proxy.uuid,
            "dns": proxy.dns,
            "dns_upstream": proxy.dns_upstream,
            "lan_address": proxy.lan_address,
            "wg_address": server.wg_address,
            "server": { "uuid": server.uuid, "name": server.name },
        }));
    }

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
