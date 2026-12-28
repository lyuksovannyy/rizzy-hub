use hub_ops::proxy::Protocol;
use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::config::hub::Hub;
use crate::models::ServiceDomain;
use crate::support::guards;

#[laravel::input]
#[validate(authenticated)]
pub struct Guard {
    /// An Authentik install's service UUID, or empty for no sign-in in front.
    #[validate(max_length(36))]
    pub authentik: Option<String>,
}

/// Puts Authentik's sign-in in front of an HTTPS domain, or takes it away.
pub async fn update(
    hub: Section<Hub>,
    service_domain: ServiceDomain,
    Valid(form): Valid<Guard>,
) -> laravel::Result<Redirect> {
    if service_domain.protocol != "http" {
        invalid!(authentik => "Only HTTPS domains can ask for a sign-in.");
    }
    let (proxy_id, authentik) = (service_domain.proxy_id, form.authentik.as_deref());
    if let Some(choice) = guards::asked_for(&hub, proxy_id, Protocol::Http, Some(&service_domain), authentik).await? {
        let (report, failed) = guards::choose(&hub, service_domain, choice, &[]).await?;
        inertia::flash(if failed { "error" } else { "toast" }, report)?;
    }

    Ok(Redirect::back())
}
