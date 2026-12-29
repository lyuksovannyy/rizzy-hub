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
use crate::support::looks::{self, AppIcons};
use crate::support::proxies::{self, LocalName, PassedOn};
use crate::support::proxy_ports;

/// The DNS servers that answer the hub's .internal and LAN names, one per proxy that runs one,
/// and the names themselves: where a WireGuard machine is sent, and where a device on the home
/// network of each server.
pub async fn index() -> laravel::Result<Page> {
    let proxies = Proxy::query()
        .with(Proxy::server)
        .order_by(Proxy::id.asc())
        .get()
        .await?;
    let app_icons = AppIcons::load().await?;
    let mut names: Vec<serde_json::Value> = Vec::new();
    let local_names = proxies::local_names().await?;
    let mut homes = Vec::new();
    for proxy in &proxies {
        if proxy.dns && proxies::lan_side(proxy).is_some() {
            homes.push((proxy, PassedOn::by(proxy, &local_names).await?.as_served(proxy)));
        }
    }
    for name in &local_names {
        let (domain, server) = (&name.domain, &name.server);
        // The same name on another port is one answer...
        let seen = |name: &serde_json::Value| {
            name["hostname"] == domain.hostname.as_str() && name["server"]["uuid"] == server.uuid.to_string()
        };
        if names.iter().any(seen) {
            continue;
        }
        // ...and it is reached as long as one of its ports is.
        let routes: Vec<&LocalName> = local_names
            .iter()
            .filter(|other| other.domain.hostname == domain.hostname && other.proxy.id == name.proxy.id)
            .collect();
        let taken = routes.iter().all(|route| route.is_held());
        let lan: Vec<_> = homes
            .iter()
            .filter(|_| domain.scope_kind() == Scope::Lan)
            .map(|(asked, passed_on)| {
                let address = name.on_lan_of(asked, passed_on);
                let reason = passed_on
                    .left_out
                    .iter()
                    .find(|(id, _)| routes.iter().any(|route| route.domain.id == *id));
                json!({
                    "server": asked.server.name,
                    "address": address,
                    "reason": reason.filter(|_| address.is_none()).map(|(_, reason)| reason),
                })
            })
            .collect();
        names.push(json!({
            "hostname": domain.hostname,
            "address": name.on_wireguard().filter(|_| !taken),
            "taken": taken.then(|| format!("port {} there belongs to something else", domain.public_port)),
            "lan": lan,
            "scope": domain.scope,
            "server": looks::machine(server),
            "service": domain.service.as_ref().map(|s| json!({
                "uuid": s.uuid,
                "name": s.name,
                "icon": app_icons.or_own(s.id, s.icon.as_deref()),
                "color": s.color,
            })),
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
                "home": home_of(proxy),
                "wg_address": server.wg_address,
                "server": looks::machine(server),
            })
        })
        .collect();

    Ok(inertia::render("LocalDns/Index", props! { servers, names }))
}

/// The home network a proxy is in: its addresses, and its name when the owner gave one.
fn home_of(proxy: &Proxy) -> Option<serde_json::Value> {
    let [a, b, c, _] = proxies::lan_side(proxy)?.octets();
    let addresses = format!("{a}.{b}.{c}.x");

    Some(json!({
        "addresses": addresses,
        "name": proxy.home_network,
    }))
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
        // A stopped service has its port still, and its next deploy would find the DNS server there.
        let addresses = [server.wireguard_ip(), proxies::lan_side(&proxy)].into_iter().flatten();
        if let Some(finding) = Box::pin(proxy_ports::finding_for_dns(&server, addresses)).await? {
            invalid!(dns => finding.message);
        }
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

    // First those whose names it will pass on: they have to know it by then.
    let missed = proxies::sync_served_through(&hub, &proxy).await?;
    match proxies::sync(&hub, &mut proxy).await? {
        Ok(output) if missed.is_empty() => inertia::flash("toast", output)?,
        Ok(_) => inertia::flash("error", format!("Saved. {}", missed.join("\n")))?,
        Err(error) => inertia::flash("error", format!("Saved, but the proxy didn't update: {error}"))?,
    }

    Ok(Redirect::back())
}
