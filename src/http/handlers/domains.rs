use laravel::inertia::{self, Page, props};
use serde::Serialize;
use serde_json::{Value, json};

use super::hosts::certificate_state;
use crate::models::{Certificate, DnsProvider, ManagedDnsRecord, Proxy, Server};
use crate::support::dns::{self, ProviderKind};

#[derive(Serialize)]
struct KindOption {
    value: &'static str,
    label: &'static str,
    supported: bool,
}

/// The connected DNS accounts and every certificate the hub holds. The zones are read live from
/// each provider, so they follow once the page is there.
pub async fn index() -> laravel::Result<Page> {
    let accounts: Vec<_> = DnsProvider::query()
        .order_by(DnsProvider::name.asc())
        .get()
        .await?
        .into_iter()
        .map(|provider| {
            json!({ "uuid": provider.uuid, "name": provider.name, "label": provider.provider_kind().label() })
        })
        .collect();
    let kinds: Vec<KindOption> = ProviderKind::ALL
        .into_iter()
        .map(|kind| KindOption {
            value: kind.slug(),
            label: kind.label(),
            supported: kind.is_supported(),
        })
        .collect();
    let certificates = certificates().await?;

    Ok(inertia::render(
        "Domains/Index",
        props! { accounts, kinds, certificates, zones => inertia::defer(zones) },
    ))
}

/// What each account's token can see, or why it couldn't be asked.
async fn zones() -> laravel::Result<Vec<Value>> {
    let managed = ManagedDnsRecord::query().get().await?;
    let mut answers = Vec::new();
    for provider in DnsProvider::query().order_by(DnsProvider::name.asc()).get().await? {
        let (zones, error) = match dns::zones(&provider).await {
            Ok(zones) => (zones, None),
            Err(error) => (Vec::new(), Some(error.to_string())),
        };
        let zones: Vec<_> = zones
            .into_iter()
            .map(|zone| {
                let kept = managed
                    .iter()
                    .filter(|record| record.dns_provider_id == provider.id && record.zone_id == zone.id)
                    .count();
                json!({ "id": zone.id, "name": zone.name, "status": zone.status, "managed_records": kept })
            })
            .collect();
        answers.push(json!({ "account": provider.uuid, "zones": zones, "error": error }));
    }

    Ok(answers)
}

/// Every certificate without its PEM: wildcards from Let's Encrypt, the ones the hub signs for
/// local names, and its own authority. What a proxy fetched by itself never reaches the hub.
async fn certificates() -> laravel::Result<Vec<Value>> {
    let proxies = Proxy::query().get().await?;
    let servers = Server::query().get().await?;

    Ok(Certificate::query()
        .filter(Certificate::kind.is_in(["wildcard", "local", "authority"]))
        .order_by(Certificate::name.asc())
        .get()
        .await?
        .into_iter()
        .map(|certificate| {
            // `local:<proxy>` holds a proxy's LAN names, `local:<proxy>:<name>` one .internal name.
            let server = certificate
                .name
                .strip_prefix("local:")
                .and_then(|rest| rest.split(':').next()?.parse::<u64>().ok())
                .and_then(|id| proxies.iter().find(|proxy| proxy.id == id))
                .and_then(|proxy| servers.iter().find(|server| server.id == proxy.server_id));
            json!({
                "kind": certificate.kind,
                "names": certificate.domains.split(',').filter(|name| !name.is_empty()).collect::<Vec<_>>(),
                "server": server.map(|server| server.name.as_str()),
                "state": certificate_state(&certificate),
                "expires_at": certificate.expires_at,
                "error": certificate.error,
            })
        })
        .collect())
}
