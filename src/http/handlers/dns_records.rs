use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde::Deserialize;

use crate::http::handlers::zones;
use crate::models::{DnsProvider, ManagedDnsRecord};
use crate::support::dns::{self, DnsError, RecordInput, Srv};

#[laravel::input]
#[validate(authenticated)]
pub struct RecordForm {
    #[validate(required, one_of("A", "AAAA", "CNAME", "TXT", "MX", "SRV"))]
    pub r#type: String,
    #[validate(
        required,
        max_length(255),
        regex("^(@|[A-Za-z0-9*_]([A-Za-z0-9_.-]*[A-Za-z0-9])?\\.?)$")
    )]
    pub name: String,
    #[validate(required, max_length(2048))]
    pub content: String,
    #[validate(min_value(1), max_value(86400))]
    pub ttl: Option<u32>,
    #[serde(default)]
    pub proxied: bool,
    #[validate(min_value(0), max_value(65535))]
    pub priority: Option<u16>,
    #[validate(min_value(0), max_value(65535))]
    pub weight: Option<u16>,
    #[validate(min_value(0), max_value(65535))]
    pub port: Option<u16>,
}

#[derive(Deserialize)]
pub struct ZoneParams {
    pub zone: String,
}

#[derive(Deserialize)]
pub struct RecordParams {
    pub zone: String,
    pub record: String,
}

pub async fn store(
    dns_provider: DnsProvider,
    Params(params): Params<ZoneParams>,
    Valid(form): Valid<RecordForm>,
) -> laravel::Result<Redirect> {
    let input = input(form)?;

    let outcome = match dns::zone(&dns_provider, &params.zone).await {
        Ok(zone) => dns::create_record(&dns_provider, &zone, &input).await,
        Err(error) => Err(error),
    };

    report(outcome.map(|record| format!("Created {} {}.", record.record_type, record.name)))
}

pub async fn update(
    dns_provider: DnsProvider,
    Params(params): Params<RecordParams>,
    Valid(form): Valid<RecordForm>,
) -> laravel::Result<Redirect> {
    if let Some(refusal) = managed_refusal(&params.record).await? {
        return Ok(refusal);
    }
    let input = input(form)?;

    let outcome = match dns::zone(&dns_provider, &params.zone).await {
        Ok(zone) => dns::update_record(&dns_provider, &zone, &params.record, &input).await,
        Err(error) => Err(error),
    };

    report(outcome.map(|record| format!("Saved {} {}.", record.record_type, record.name)))
}

pub async fn destroy(dns_provider: DnsProvider, Params(params): Params<RecordParams>) -> laravel::Result<Redirect> {
    if let Some(refusal) = managed_refusal(&params.record).await? {
        return Ok(refusal);
    }

    let outcome = dns::delete_record(&dns_provider, &params.zone, &params.record).await;

    report(outcome.map(|()| "Record deleted.".to_owned()))
}

fn input(form: RecordForm) -> laravel::Result<RecordInput> {
    let ttl = form.ttl.unwrap_or(1);
    if ttl != 1 && ttl < 60 {
        invalid!(ttl => "Use Auto or at least 60 seconds.");
    }

    let srv = if form.r#type == "SRV" {
        let (Some(priority), Some(weight), Some(port)) = (form.priority, form.weight, form.port) else {
            invalid!(port => "SRV records need a priority, a weight and a port.");
        };
        Some(Srv {
            priority,
            weight,
            port,
            target: form.content.trim().trim_end_matches('.').to_owned(),
        })
    } else {
        None
    };

    Ok(RecordInput {
        record_type: form.r#type,
        name: form.name,
        content: form.content.trim().to_owned(),
        ttl,
        proxied: form.proxied,
        priority: form.priority,
        srv,
        comment: None,
    })
}

/// Hub-owned records are changed through their owner, never by hand...
async fn managed_refusal(record_id: &str) -> laravel::Result<Option<Redirect>> {
    let managed = ManagedDnsRecord::query()
        .filter(ManagedDnsRecord::record_id.eq(record_id))
        .first()
        .await?;

    match managed {
        Some(managed) => report(Err(DnsError::Api(format!(
            "The hub keeps this record for {}. Change it there.",
            zones::owner(&managed).await?.0
        ))))
        .map(Some),
        None => Ok(None),
    }
}

fn report(outcome: Result<String, DnsError>) -> laravel::Result<Redirect> {
    match outcome {
        Ok(message) => inertia::flash("toast", message)?,
        Err(error) => inertia::flash("error", error.to_string())?,
    }

    Ok(Redirect::back())
}
