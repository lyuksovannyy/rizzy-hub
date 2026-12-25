use hub_ops::{ContainerDetails, inventory};
use laravel::config::Section;
use laravel::inertia::{self, Props};
use laravel::prelude::*;
use serde::Serialize;
use serde_json::json;

use crate::config::hub::Hub;
use crate::support::machines::{self, Machine, Owner, Owners};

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
    status: String,
    status_detail: Option<String>,
    owner: Option<Owner>,
    /// The hub's own, which can't be stopped or removed here.
    protected: bool,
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
    let owners = Owners::load().await?;

    Ok(match machines::answer(machine.engine.details()).await {
        Ok(containers) => json!({
            "rows": containers.into_iter().map(|container| row(container, &owners)).collect::<Vec<_>>(),
            "error": null,
        }),
        Err(error) => json!({ "rows": [], "error": error }),
    })
}

fn row(details: ContainerDetails, owners: &Owners) -> Row {
    let (status, status_detail) = details.condition();

    Row {
        status: status.to_owned(),
        status_detail,
        owner: owners.of(&details.name, &details.labels),
        protected: inventory::is_hubs_own(&details.name),
        details,
    }
}
