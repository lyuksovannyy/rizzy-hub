use laravel::config::Section;
use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;
use laravel::task;
use laravel::validation::invalid;

use crate::config::hub::Hub;
use crate::models::{Service, ServiceDomain};
use crate::support::sso_wiring::{self, Subject};
use crate::support::{authentik, authentik_setup, guards, proxies};

#[laravel::input]
#[validate(authenticated)]
pub struct Guard {
    /// An Authentik install's service UUID, or empty for no sign-in in front.
    #[validate(max_length(36))]
    pub authentik: Option<String>,
}

/// Puts Authentik's sign-in in front of an HTTPS domain, or takes it away. Authentik learns the
/// domain in the background, and its proxy starts to ask once the outpost guards it.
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

    if next.is_none() {
        // First: a run that waits to wire it looks at this right before it guards the domain.
        sso_wiring::turned_off(&Subject::Guard(Box::new(service_domain.clone()))).await?;
    }
    update!(service_domain {
        authentik_id: next,
        guarded: next.is_some(),
        guard_slug: next.map(|_| authentik::guard_slug(&service_domain.hostname)),
        // What guarded it goes on until the new one does.
        guarded_by_id: service_domain.guarded_by_id.filter(|_| next.is_some()),
        open_until: next.and_then(|_| guards::open_until(&service_domain)),
    })
    .await?;
    let taken_away = match next {
        None => Some(proxies::sync_affected(&hub, service_domain.proxy_id).await?),
        Some(_) => None,
    };

    let (hub, domain) = (Hub::clone(&hub), service_domain.clone());
    task::background(async move {
        let guarded = match &authentik {
            Some(authentik) => guards::set_up(&hub, &domain, authentik).await?,
            None => true,
        };
        if guarded
            && let Some(old) = previous.filter(|id| Some(*id) != next)
            && let Some(old) = Service::find(old).await?
            && let Err(error) = authentik::forget_guard(&hub, &old_slug, &old).await
        {
            tracing::warn!(%error, domain = %domain.hostname, "couldn't remove the domain from Authentik");
        }
        Ok(())
    })?;

    let hostname = &service_domain.hostname;
    let message = match &taken_away {
        Some(Err(error)) => format!("Saved, but the proxy didn't take it: {error}"),
        Some(Ok(_)) => format!("{hostname} no longer asks for a sign-in."),
        None => format!(
            "Setting up the sign-in of {hostname}. Visitors are asked for it as soon as Authentik knows the domain, usually within 20 seconds."
        ),
    };
    inertia::flash(
        if matches!(taken_away, Some(Err(_))) {
            "error"
        } else {
            "toast"
        },
        message,
    )?;

    Ok(Redirect::back())
}
