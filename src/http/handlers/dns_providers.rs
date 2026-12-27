use laravel::inertia;
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::http::handlers::domains;
use crate::models::DnsProvider;
use crate::support::dns::{self, DnsError, ProviderKind};

#[laravel::input]
#[validate(authenticated)]
pub struct NewProvider {
    #[validate(required, max_length(100))]
    pub name: String,
    #[validate(required, one_of("cloudflare", "hostinger", "namecheap"))]
    pub kind: String,
    #[validate(required, max_length(500))]
    pub token: String,
}

/// Saves a DNS account only after its token has listed zones once.
pub async fn store(Valid(form): Valid<NewProvider>) -> laravel::Result<Redirect> {
    let Some(kind) = ProviderKind::parse(&form.kind).filter(|kind| kind.is_supported()) else {
        invalid!(kind => "Only Cloudflare works for now.");
    };
    let token = form.token.trim();

    let zones = match dns::verify(kind, token).await {
        Ok(zones) => zones,
        Err(DnsError::Api(message) | DnsError::Refused(message)) => {
            invalid!(token => format!("Cloudflare refused this token: {message}"))
        }
        Err(error) => invalid!(token => error.to_string()),
    };

    create!(DnsProvider {
        name: &form.name,
        kind: kind.slug(),
        token: token
    })
    .await?;
    inertia::flash("toast", format!("{} connected, {zones} zone(s) visible.", form.name))?;

    Ok(redirect!(domains::index))
}

/// Forgets the account. Records stay at the provider; hub-owned ones are no longer tracked.
pub async fn destroy(dns_provider: DnsProvider) -> laravel::Result<Redirect> {
    dns_provider.delete().await?;

    Ok(redirect!(domains::index))
}
