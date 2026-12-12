use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde::Deserialize;

use crate::models::{DnsProvider, ManagedDnsRecord};
use crate::support::dns::{self, EDITABLE_TYPES, PROXIABLE_TYPES};

#[derive(Deserialize)]
pub struct ZoneParams {
    pub zone: String,
}

/// One zone's records, read live from the provider.
pub async fn show(dns_provider: DnsProvider, Params(params): Params<ZoneParams>) -> laravel::Result<Page> {
    let (zone, records, error) = match dns::zone(&dns_provider, &params.zone).await {
        Ok(zone) => match dns::records(&dns_provider, &zone).await {
            Ok(records) => (Some(zone), records, None),
            Err(error) => (Some(zone), Vec::new(), Some(error.to_string())),
        },
        Err(error) => (None, Vec::new(), Some(error.to_string())),
    };
    let managed = ManagedDnsRecord::query()
        .filter(ManagedDnsRecord::dns_provider_id.eq(dns_provider.id))
        .filter(ManagedDnsRecord::zone_id.eq(&params.zone))
        .get()
        .await?;

    Ok(inertia::render(
        "Domains/Zone",
        props! {
            provider => dns_provider,
            zone_id => params.zone,
            zone,
            records,
            managed,
            error,
            editable_types => EDITABLE_TYPES,
            proxiable_types => PROXIABLE_TYPES,
        },
    ))
}
