use laravel::inertia::{self, Page, props};
use serde::Serialize;

use crate::models::{Certificate, DnsProvider};
use crate::support::dns::{self, ProviderKind, Zone};

#[derive(Serialize)]
struct ProviderZones {
    provider: DnsProvider,
    label: &'static str,
    zones: Vec<Zone>,
    error: Option<String>,
}

#[derive(Serialize)]
struct KindOption {
    value: &'static str,
    label: &'static str,
    supported: bool,
}

/// Every connected DNS account with the zones its token can see.
pub async fn index() -> laravel::Result<Page> {
    let mut providers = Vec::new();

    for provider in DnsProvider::query().order_by(DnsProvider::name.asc()).get().await? {
        let (zones, error) = match dns::zones(&provider).await {
            Ok(zones) => (zones, None),
            Err(error) => (Vec::new(), Some(error.to_string())),
        };
        let label = provider.provider_kind().label();

        providers.push(ProviderZones {
            provider,
            label,
            zones,
            error,
        });
    }

    let kinds: Vec<KindOption> = ProviderKind::ALL
        .into_iter()
        .map(|kind| KindOption {
            value: kind.slug(),
            label: kind.label(),
            supported: kind.is_supported(),
        })
        .collect();

    let certificates = Certificate::query()
        .filter(Certificate::kind.eq("wildcard"))
        .order_by(Certificate::name.asc())
        .get()
        .await?;

    Ok(inertia::render(
        "Domains/Index",
        props! { providers, kinds, certificates },
    ))
}
