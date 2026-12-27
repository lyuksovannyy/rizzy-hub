use hub_ops::proxy::Scope;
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

/// The DNS servers that answer the hub's .internal and LAN names, one per proxy that runs one,
/// and the names themselves: where a WireGuard machine is sent, and where a device on the home
/// network of each server.
pub async fn index() -> laravel::Result<Page> {
    let proxies = Proxy::query()
        .with(Proxy::server)
        .order_by(Proxy::id.asc())
        .get()
        .await?;
    let on_a_lan: Vec<&Proxy> = proxies
        .iter()
        .filter(|proxy| proxy.dns && proxies::lan_side(proxy).is_some())
        .collect();

    let mut names: Vec<serde_json::Value> = Vec::new();
    for name in proxies::local_names().await? {
        let (domain, server) = (&name.domain, &name.server);
        // The same name on another port is one answer.
        let seen = |name: &serde_json::Value| {
            name["hostname"] == domain.hostname.as_str() && name["server"]["uuid"] == server.uuid.to_string()
        };
        if names.iter().any(seen) {
            continue;
        }
        let lan: Vec<_> = on_a_lan
            .iter()
            .filter(|_| domain.scope_kind() == Scope::Lan)
            .map(|asked| json!({ "server": asked.server.name, "address": name.on_lan_of(asked) }))
            .collect();
        names.push(json!({
            "hostname": domain.hostname,
            "address": name.on_wireguard(),
            "lan": lan,
            "scope": domain.scope,
            "server": { "uuid": server.uuid, "name": server.name },
            "service": domain.service.as_ref().map(|s| json!({ "uuid": s.uuid, "name": s.name })),
        }));
    }
    let servers: Vec<_> = proxies
        .iter()
        .map(|proxy| {
            let server = &proxy.server;
            json!({
                "uuid": proxy.uuid,
                "dns": proxy.dns,
                "dns_upstream": proxy.dns_upstream,
                "lan_address": proxies::lan_side(proxy),
                "wg_address": server.wg_address,
                "server": { "uuid": server.uuid, "name": server.name },
            })
        })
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
                    invalid!(dns => format!(
                        "The DNS server needs root once to bind port 53. On the server, run:\n{command}\n\nThen try again. ({reason})"
                    ));
                }
                Err(error) => invalid!(dns => error.to_string()),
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
