use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::ServiceDomain;
use crate::support::guards;

/// Takes Authentik's sign-in away from a domain, for the page that lists every sign-in. A domain gets
/// one in its own form.
pub async fn destroy(hub: Section<Hub>, service_domain: ServiceDomain) -> laravel::Result<Redirect> {
    if service_domain.is_guarded() {
        let (report, failed) = guards::choose(&hub, service_domain, guards::Choice::none(), &[]).await?;
        inertia::flash(if failed { "error" } else { "toast" }, report)?;
    }

    Ok(Redirect::back())
}
