use laravel::config::Section;
use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;
use laravel::task;
use laravel::validation::invalid;

use crate::config::hub::Hub;
use crate::models::{Service, ServiceDomain};
use crate::support::{authentik, authentik_setup, guards, proxies};

#[laravel::input]
#[validate(authenticated)]
pub struct Guard {
    /// An Authentik install's service UUID, or empty for no sign-in in front.
    #[validate(max_length(36))]
    pub authentik: Option<String>,
}

/// Puts Authentik's sign-in in front of an HTTPS domain, or takes it away: the proxy asks the
/// install's embedded outpost about every request, and Authentik learns the domain in the
/// background.
pub async fn update(
    hub: Section<Hub>,
    mut service_domain: ServiceDomain,
    Valid(form): Valid<Guard>,
) -> laravel::Result<Redirect> {
    if service_domain.protocol != "http" {
        invalid!(authentik => "Only HTTPS domains can ask for a sign-in.");
    }
    let chosen = match form.authentik.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        None => None,
        Some(uuid) => match Service::by_uuid(uuid).await? {
            Some(service) => Some(service),
            None => invalid!(authentik => "Pick an Authentik install."),
        },
    };
    let previous = service_domain.authentik_id;
    let old_slug = authentik::slug_of_guard(&service_domain);
    let next = chosen.as_ref().map(|a| a.id);
    if previous == next && service_domain.is_guarded() == next.is_some() {
        return Ok(Redirect::back());
    }
    let authentik = match chosen {
        None => None,
        Some(service) => match authentik_setup::ready(&service).await? {
            Ok(ready) => Some(ready),
            Err(reason) => invalid!(authentik => reason),
        },
    };
    if let Some(authentik) = &authentik
        && guards::verify(&hub, authentik).await?.is_none()
    {
        invalid!(authentik => format!("The hub doesn't see {}'s web server on its machine's WireGuard address, so the proxy can't ask it. Deploy it again.", authentik.name));
    }

    update!(service_domain {
        authentik_id: next,
        guarded: next.is_some(),
        guard_slug: next.map(|_| authentik::guard_slug(&service_domain.hostname)),
    })
    .await?;
    let synced = proxies::sync_affected(&hub, service_domain.proxy_id).await?;

    let (hub, domain) = (Hub::clone(&hub), service_domain.clone());
    task::background(async move {
        if let Some(old) = previous.filter(|id| Some(*id) != next)
            && let Some(old) = Service::find(old).await?
            && let Err(error) = authentik::forget_guard(&hub, &old_slug, &old).await
        {
            tracing::warn!(%error, domain = %domain.hostname, "couldn't remove the domain from Authentik");
        }
        if let Some(authentik) = authentik
            && let Err(error) = authentik::sync_guard(&hub, &domain, &authentik).await
        {
            tracing::warn!(%error, domain = %domain.hostname, "couldn't add the domain to Authentik");
        }
        Ok(())
    })?;

    let message = match (&synced, next) {
        (Err(error), _) => format!("Saved, but the proxy didn't take it: {error}"),
        (Ok(_), Some(_)) => format!(
            "{} now asks for an Authentik sign-in. Authentik learns it in the background; redeploy Authentik if it was down.",
            service_domain.hostname
        ),
        (Ok(_), None) => format!("{} no longer asks for a sign-in.", service_domain.hostname),
    };
    inertia::flash(if synced.is_ok() { "toast" } else { "error" }, message)?;

    Ok(Redirect::back())
}
