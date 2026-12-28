use std::collections::HashMap;

use hub_ops::{Action, ContainerDetails, Display};
use laravel::config::Section;
use laravel::inertia::{self, Props};
use laravel::prelude::*;
use serde::Serialize;
use serde_json::json;

use crate::config::hub::Hub;
use crate::http::handlers::container_actions::refusal;
use crate::support::displays::Displays;
use crate::support::image_updates::{self, Foreign};
use crate::support::machines::{self, Busy, Machine, Owner, Owners};

#[laravel::query]
pub struct ContainerFilters {
    /// The machine other pages link to; the list keeps it as its own filter.
    pub server: Option<String>,
}

/// A container as the list shows it, with who it belongs to and what may be done to it.
#[derive(Serialize)]
struct Row {
    #[serde(flatten)]
    details: ContainerDetails,
    display: Display,
    status: String,
    status_detail: Option<String>,
    owner: Option<Owner>,
    /// What the hub is doing with it, so nobody else may start, stop, restart or remove it now.
    busy: Option<&'static str>,
    /// Why it is never stopped, removed or restarted here. Set for the hub's own.
    kept: Option<String>,
    no_restart: Option<String>,
    /// A newer image is out for one the hub didn't start, so nobody can install it here.
    update: Option<Newer>,
}

#[derive(Serialize)]
struct Newer {
    version: Option<String>,
}

/// Each machine is asked in a request of its own, so the ones that answer don't wait for one
/// that is down.
pub async fn index(hub: Section<Hub>, Query(filters): Query<ContainerFilters>) -> laravel::Result<Response> {
    if let Some(server) = filters.server {
        let machine = Machine::find(&server, &hub).await?;
        return Ok(Redirect::to(format!("/containers?containers.f.server={}", machine.id)).into_response());
    }

    let machines = Machine::all(&hub).await?;
    let mut props = Props::new().with("machines", &machines);
    for machine in machines {
        props.insert(
            format!("on_{}", machine.id),
            inertia::defer({
                let machine = machine.clone();
                async move || rows(&machine).await
            })
            .group(machine.id),
        );
    }

    Ok(inertia::render("Containers/Index", props).into_response())
}

async fn rows(machine: &Machine) -> laravel::Result<serde_json::Value> {
    let displays = Displays::load().await?;
    let owners = Owners::load(&displays).await?;
    let containers = machines::answer(machine.engine.details()).await;
    let mut newer: HashMap<String, Newer> = image_updates::foreign_on(machine)
        .await
        .map(|look| look.containers)
        .unwrap_or_default()
        .into_iter()
        .filter(|container| container.state == "available")
        .map(|Foreign { id, version, .. }| (id, Newer { version }))
        .collect();
    // After the machine answered, which can take a while.
    let busy = Busy::load().await?;

    Ok(match containers {
        Ok(containers) => json!({
            "rows": containers
                .into_iter()
                .map(|container| {
                    let update = newer.remove(&container.id);
                    row(machine, container, &displays, &owners, &busy, update)
                })
                .collect::<Vec<_>>(),
            "error": null,
        }),
        Err(error) => json!({ "rows": [], "error": error }),
    })
}

fn row(
    machine: &Machine,
    details: ContainerDetails,
    displays: &Displays,
    owners: &Owners,
    busy: &Busy,
    update: Option<Newer>,
) -> Row {
    let (status, status_detail) = details.condition();

    Row {
        status: status.to_owned(),
        status_detail,
        display: displays.of(&details.name, &details.image, &details.labels),
        owner: owners.of(&details.name, &details.labels),
        busy: busy.reason(&details.labels),
        kept: refusal(machine, &details, Action::Remove),
        no_restart: refusal(machine, &details, Action::Restart),
        update,
        details,
    }
}
