use hub_ops::{ContainerDetails, inventory};
use laravel::config::Section;
use laravel::inertia::{self, Page, Props};
use laravel::prelude::*;
use laravel::task;
use laravel::validation::invalid;
use serde::Serialize;
use serde_json::json;

use crate::config::hub::Hub;
use crate::support::machines::{self, Machine, Owner, Owners};

#[derive(Serialize)]
struct Row {
    #[serde(flatten)]
    volume: inventory::Volume,
    /// `None` when the engine could not add it up in time.
    size: Option<u64>,
    used_by: Vec<String>,
    owner: Option<Owner>,
    /// Why it can't be deleted here.
    kept: Option<String>,
}

pub async fn index(hub: Section<Hub>) -> laravel::Result<Page> {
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

    Ok(inertia::render("Containers/Volumes", props))
}

async fn rows(machine: &Machine) -> laravel::Result<serde_json::Value> {
    let owners = Owners::load().await?;
    let found = machines::answer(async {
        let sizes = async { Ok(machine.engine.volume_sizes().await.ok()) };
        task::try_join!(machine.engine.volumes(), machine.engine.details(), sizes)
    });

    Ok(match found.await {
        Ok((volumes, containers, sizes)) => {
            let sizes = sizes.unwrap_or_default();
            let rows: Vec<Row> = volumes
                .into_iter()
                .map(|volume| {
                    let users = users(&volume.name, &containers);
                    let owner = owners.of(&volume.name, &volume.labels);

                    Row {
                        size: sizes.get(&volume.name).copied(),
                        kept: kept_because(&volume, &users, owner.as_ref()),
                        used_by: users,
                        owner,
                        volume,
                    }
                })
                .collect();
            json!({ "rows": rows, "error": null })
        }
        Err(error) => json!({ "rows": [], "error": error }),
    })
}

#[laravel::input]
#[validate(authenticated)]
pub struct DeleteVolume {
    /// The volume's name, typed by hand.
    #[validate(required)]
    pub name: String,
}

/// Deletes one volume and its data for good. There is no way to do this to several at once.
pub async fn destroy(
    hub: Section<Hub>,
    Params((server, volume)): Params<(String, String)>,
    Valid(form): Valid<DeleteVolume>,
) -> laravel::Result<Redirect> {
    if form.name.trim() != volume {
        invalid!(name => "Type the volume's name exactly as it is shown.");
    }
    let machine = Machine::find(&server, &hub).await?;
    let owners = Owners::load().await?;

    let found = machines::answer(async { task::try_join!(machine.engine.volumes(), machine.engine.details()) });
    let refused = match found.await {
        Ok((volumes, containers)) => {
            let volume = volumes
                .iter()
                .find(|found| found.name == volume)
                .ok_or_else(|| laravel::abort(404))?;
            let owner = owners.of(&volume.name, &volume.labels);
            kept_because(volume, &users(&volume.name, &containers), owner.as_ref())
        }
        Err(error) => Some(error),
    };
    if let Some(reason) = refused {
        inertia::flash("error", format!("{volume} was not deleted. {reason}"))?;
        return Ok(Redirect::back());
    }

    match machine.engine.remove_volume(&volume).await {
        Ok(()) => inertia::flash("toast", format!("Deleted {volume} on {}.", machine.name))?,
        Err(error) => inertia::flash("error", format!("{volume} was not deleted: {error}"))?,
    }

    Ok(Redirect::back())
}

fn users(volume: &str, containers: &[ContainerDetails]) -> Vec<String> {
    containers
        .iter()
        .filter(|container| container.uses_volume(volume))
        .map(|container| container.name.clone())
        .collect()
}

/// Unused isn't unwanted: a service that is stopped or being deployed has no containers, but its
/// data is still its data.
fn kept_because(volume: &inventory::Volume, users: &[String], owner: Option<&Owner>) -> Option<String> {
    match owner {
        _ if inventory::hubs_part(&volume.name, &volume.labels).is_some() => {
            Some("Rizzy Hub keeps its data in it.".into())
        }
        Some(owner) if owner.kind == "service" || owner.kind == "database" => Some(format!(
            "It belongs to the {} {}. Remove that with its data instead.",
            owner.kind, owner.name
        )),
        _ if !users.is_empty() => Some(format!("Used by {}.", users.join(", "))),
        _ => None,
    }
}
