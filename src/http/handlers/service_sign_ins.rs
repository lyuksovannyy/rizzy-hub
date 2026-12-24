use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;
use laravel::task;
use laravel::validation::invalid;

use crate::config::hub::Hub;
use crate::models::Service;
use crate::support::authentik::{self, Client};
use crate::support::authentik_setup;
use crate::support::deploys::{self, Action};

#[laravel::input]
#[validate(authenticated)]
pub struct NewSignIn {
    /// The Authentik install's service UUID.
    #[validate(required, max_length(36))]
    pub authentik: String,
}

/// Makes a catalog Grafana or Forgejo sign in through an Authentik install, then redeploys
/// it; the deploy registers it in Authentik.
pub async fn store(
    hub: Section<Hub>,
    mut service: Service,
    Valid(form): Valid<NewSignIn>,
) -> laravel::Result<Redirect> {
    let Some(authentik) = Service::by_uuid(&form.authentik).await? else {
        invalid!(authentik => "Pick an Authentik install.");
    };
    let authentik = match authentik_setup::ready(&authentik).await? {
        Ok(ready) => ready,
        Err(reason) => invalid!(authentik => reason),
    };
    if Client::of(&service).is_none() {
        invalid!(authentik => "Only Grafana and Forgejo from the catalog sign in through Authentik.");
    }
    if deploys::busy(&service).await? {
        inertia::flash("error", "A deploy is already running. Try again when it's done.")?;
        return Ok(Redirect::back());
    }
    let previous = service.authentik_id.filter(|id| *id != authentik.id);
    let old_slug = service.variables().remove("SSO_SLUG");

    let kind = match authentik::link(&hub, &mut service, &authentik).await {
        Ok(kind) => kind,
        Err(message) => invalid!(authentik => message),
    };
    if let (Some(id), Some(slug)) = (previous, old_slug) {
        forget_later(&hub, &service, Some(id), slug)?;
    }
    deploys::start(&service, Action::Deploy, Hub::clone(&hub)).await?;
    inertia::flash(
        "toast",
        format!(
            "{} now signs in through {}. Redeploying; the deploy log shows when Authentik knows it.",
            kind.label(),
            authentik.name
        ),
    )?;

    Ok(Redirect::back())
}

/// Back to the app's own login: the variables go, Authentik forgets the app and Forgejo its
/// login source.
pub async fn destroy(hub: Section<Hub>, mut service: Service) -> laravel::Result<Redirect> {
    let authentik_id = service.authentik_id;
    if authentik_id.is_none() && !authentik::is_stranded(&service) {
        return Ok(Redirect::back());
    }
    if deploys::busy(&service).await? {
        inertia::flash("error", "A deploy is already running. Try again when it's done.")?;
        return Ok(Redirect::back());
    }
    let slug = service.variables().remove("SSO_SLUG");

    authentik::unlink(&mut service).await?;
    if let Some(slug) = slug {
        forget_later(&hub, &service, authentik_id, slug)?;
    }
    if Client::of(&service) == Some(Client::Grafana) {
        deploys::start(&service, Action::Deploy, Hub::clone(&hub)).await?;
    }
    inertia::flash("toast", format!("{} uses its own login again.", service.name))?;

    Ok(Redirect::back())
}

fn forget_later(hub: &Hub, client: &Service, authentik_id: Option<u64>, slug: String) -> laravel::Result<()> {
    let (hub, client) = (Hub::clone(hub), client.clone());
    task::background(async move {
        let authentik = match authentik_id {
            Some(id) => Service::find(id).await?,
            None => None,
        };
        if let Err(error) = authentik::forget_client(&hub, &client, authentik.as_ref(), &slug).await {
            tracing::warn!(%error, service = %client.name, "couldn't remove the app from Authentik");
        }
        Ok(())
    })?;

    Ok(())
}
