use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;
use laravel::task;

use crate::config::hub::Hub;
use crate::models::Service;
use crate::support::authentik::{self, Client};
use crate::support::deploys::{self, Action};

/// Back to the app's own login: the variables go, Authentik forgets the app and Forgejo its
/// login source.
pub async fn destroy(hub: Section<Hub>, mut service: Service) -> laravel::Result<Redirect> {
    let authentik_id = service.authentik_id;
    if authentik_id.is_none() && !authentik::is_stranded(&service) {
        return Ok(Redirect::back());
    }
    if deploys::busy(&service).await? {
        inertia::flash("error", deploys::busy_message(&service).await?)?;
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
