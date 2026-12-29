//! The reverse proxies' access logs in Grafana. A Grafana from the catalog runs Loki next to
//! it, and every proxy's Traefik sends its access log there over OTLP, so nothing has to be
//! wired by hand and no shipper runs on the servers. The oldest such Grafana takes the logs.

use laravel::model::update;

use crate::config::hub::Hub;
use crate::models::{Proxy, Server, Service};
use crate::support::authentik::Client;
use crate::support::{catalog, proxies};

/// Grafana's Loki port as the proxies reach it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sink {
    pub grafana_id: u64,
    pub endpoint: String,
}

fn is_grafana(service: &Service) -> bool {
    Client::of(service) == Some(Client::Grafana)
}

fn loki_port(service: &Service) -> Option<u16> {
    service
        .variables()
        .get(catalog::LOKI_PORT.variable)
        .and_then(|port| port.trim().parse().ok())
}

/// The Grafana that takes the proxies' logs, if one with Loki runs on a machine the proxies
/// reach over WireGuard.
pub async fn sink() -> laravel::Result<Option<Sink>> {
    let installs = Service::query().order_by(Service::id.asc()).get().await?;
    for grafana in installs.iter().filter(|s| is_grafana(s)) {
        let Some(port) = loki_port(grafana) else {
            continue;
        };
        if let Some(address) = proxies::upstream(grafana).await? {
            return Ok(Some(Sink {
                grafana_id: grafana.id,
                endpoint: format!("http://{address}:{port}/otlp/v1/logs"),
            }));
        }
    }

    Ok(None)
}

/// What the proxies' Traefik is told about access logs.
pub async fn for_proxy(server: &Server) -> laravel::Result<Option<hub_ops::proxy::AccessLogs>> {
    Ok(sink().await?.map(|sink| hub_ops::proxy::AccessLogs {
        endpoint: sink.endpoint,
        server: server.name.clone(),
    }))
}

/// Gives a Grafana installed before proxy logs existed a free port for Loki, and the catalog's
/// Compose file with Loki unless it has it already (connecting Authentik refreshes it too, but
/// adds no port). Only catalog installs, recognised by their `BIND_IP` binding, are touched, and
/// only a Compose file nobody edited is replaced. Runs before its deploy.
pub async fn upgrade(service: &mut Service) -> laravel::Result<Option<String>> {
    if !is_grafana(service) || loki_port(service).is_some() || !service.compose.contains("${BIND_IP}") {
        return Ok(None);
    }
    let Some(app) = catalog::find("grafana") else {
        return Ok(None);
    };
    let has_loki = service.compose.contains("grafana/loki");
    if !has_loki && !app.released(&service.compose) {
        return Ok(None);
    }

    let port = match catalog::free_port(service.server_id, catalog::LOKI_PORT.default).await? {
        Ok(port) => port,
        Err(reason) => return Ok(Some(format!("! The proxies' access logs have no Loki yet: {reason}"))),
    };
    let mut env = service.env.as_deref().map(String::to_owned).unwrap_or_default();
    if !env.is_empty() && !env.ends_with('\n') {
        env.push('\n');
    }
    env.push_str(&format!("{}={port}\n", catalog::LOKI_PORT.variable));

    if has_loki {
        update!(service { env: Some(env) }).await?;
        return Ok(Some(format!("▸ Gave Loki port {port} for the proxies' access logs")));
    }
    update!(service {
        compose: app.compose.to_owned(),
        env: Some(env),
    })
    .await?;

    Ok(Some(format!(
        "▸ Added Loki on port {port} for the proxies' access logs (Compose file refreshed from the catalog)"
    )))
}

/// After a Grafana deploy or removal: points every proxy at whichever Grafana takes the logs now.
pub async fn grafana_changed(hub: &Hub, service: &Service) -> laravel::Result<Option<String>> {
    if !is_grafana(service) {
        return Ok(None);
    }

    let mut report = Vec::new();
    for mut proxy in Proxy::query().order_by(Proxy::id.asc()).get().await? {
        let server = Server::find_or_fail(proxy.server_id).await?;
        report.push(match proxies::sync(hub, &mut proxy).await? {
            Ok(_) => format!("✓ proxy on {}: access logs updated", server.name),
            Err(error) => format!("! proxy on {}: {error}", server.name),
        });
    }

    Ok((!report.is_empty()).then(|| report.join("\n")))
}
