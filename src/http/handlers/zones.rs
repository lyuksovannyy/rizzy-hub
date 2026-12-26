use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde::Deserialize;
use serde_json::json;

use crate::models::{Certificate, DnsProvider, ManagedDnsRecord, Service, ServiceDomain};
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
    let zone_name = match &zone {
        Some(zone) => Some(zone.name.clone()),
        None => dns::last_name(&dns_provider, &params.zone).await,
    };
    let mut managed = Vec::new();
    for record in ManagedDnsRecord::query()
        .filter(ManagedDnsRecord::dns_provider_id.eq(dns_provider.id))
        .filter(ManagedDnsRecord::zone_id.eq(&params.zone))
        .get()
        .await?
    {
        let (owner, service) = owner(&record).await?;
        managed.push(json!({ "record_id": record.record_id, "owner": owner, "service": service }));
    }

    Ok(inertia::render(
        "Domains/Zone",
        props! {
            provider => json!({ "uuid": dns_provider.uuid, "name": dns_provider.name }),
            zone_id => params.zone,
            zone,
            zone_name,
            records,
            managed,
            error,
            editable_types => EDITABLE_TYPES,
            proxiable_types => PROXIABLE_TYPES,
        },
    ))
}

/// Whom the hub keeps a record for, in words, and the UUID of its service when it has one.
pub(super) async fn owner(record: &ManagedDnsRecord) -> laravel::Result<(String, Option<String>)> {
    let (kind, id) = record.owner.split_once(':').unwrap_or((record.owner.as_str(), ""));
    let id: u64 = id.parse().unwrap_or_default();

    Ok(match kind {
        "domain" => match ServiceDomain::find(id).await? {
            Some(domain) => match domain.service_id {
                Some(service) => match Service::find(service).await? {
                    Some(service) => (format!("the service {}", service.name), Some(service.uuid.to_string())),
                    None => (format!("the host {}", domain.hostname), None),
                },
                None => (format!("the outside route {}", domain.hostname), None),
            },
            None => ("a host that is gone".into(), None),
        },
        "certificate" => match Certificate::find(id).await? {
            Some(certificate) => (format!("the certificate {}", certificate.name), None),
            None => ("a certificate that is gone".into(), None),
        },
        _ => (record.owner.clone(), None),
    })
}
