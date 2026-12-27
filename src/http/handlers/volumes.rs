use hub_ops::{ContainerDetails, Display, inventory};
use laravel::config::Section;
use laravel::inertia::{self, Page, Props};
use laravel::prelude::*;
use laravel::task;
use laravel::validation::invalid;
use serde::Serialize;
use serde_json::json;

use crate::config::hub::Hub;
use crate::support::displays::{self, Displays};
use crate::support::machines::{self, Machine, Owner, Owners};
use crate::support::volume_helpers::users;

#[derive(Serialize)]
struct Row {
    #[serde(flatten)]
    volume: inventory::Volume,
    /// `None` when the engine could not add it up in time.
    size: Option<u64>,
    used_by: Vec<User>,
    owner: Option<Owner>,
    /// Why it can't be deleted here.
    kept: Option<String>,
}

/// A container that mounts the volume.
#[derive(Serialize)]
struct User {
    container: String,
    display: Display,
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
    let displays = Displays::load().await?;
    let owners = Owners::load(&displays).await?;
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
                        kept: kept_because(&volume, &users, owner.as_ref(), &displays),
                        used_by: users
                            .into_iter()
                            .map(|container| User {
                                container: container.name.clone(),
                                display: displays.of(&container.name, &container.image, &container.labels),
                            })
                            .collect(),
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
    let displays = Displays::load().await?;
    let owners = Owners::load(&displays).await?;

    let found = machines::answer(async { task::try_join!(machine.engine.volumes(), machine.engine.details()) });
    let refused = match found.await {
        Ok((volumes, containers)) => {
            let volume = volumes
                .iter()
                .find(|found| found.name == volume)
                .ok_or_else(|| laravel::abort(404))?;
            let owner = owners.of(&volume.name, &volume.labels);
            kept_because(volume, &users(&volume.name, &containers), owner.as_ref(), &displays)
        }
        Err(error) => Some(error),
    };
    if let Some(reason) = refused {
        inertia::flash("error", format!("{volume} was not deleted. {reason}"))?;
        return Ok(Redirect::back());
    }

    // Files or a terminal somebody has open on it would keep it...
    let removed = async {
        machine.engine.remove_helpers(std::slice::from_ref(&volume)).await?;
        machine.engine.remove_volume(&volume).await
    };
    match removed.await {
        Ok(()) => inertia::flash("toast", format!("Deleted {volume} on {}.", machine.name))?,
        Err(error) => inertia::flash("error", format!("{volume} was not deleted: {error}"))?,
    }

    Ok(Redirect::back())
}

/// Unused isn't unwanted: a service that is stopped or being deployed has no containers, but its
/// data is still its data.
fn kept_because(
    volume: &inventory::Volume,
    users: &[&ContainerDetails],
    owner: Option<&Owner>,
    displays: &Displays,
) -> Option<String> {
    match owner {
        _ if inventory::hubs_part(&volume.name, &volume.labels).is_some() => {
            Some("Rizzy Hub keeps its data in it.".into())
        }
        Some(owner) if owner.kind == "service" || owner.kind == "database" => Some(format!(
            "It belongs to the {} {}. Remove that with its data instead.",
            owner.kind, owner.name
        )),
        _ if !users.is_empty() => {
            let names: Vec<_> = users
                .iter()
                .map(|container| {
                    let display = displays.of(&container.name, &container.image, &container.labels);
                    displays::called(&container.name, &display)
                })
                .collect();
            Some(format!("Used by {}.", names.join(", ")))
        }
        _ => None,
    }
}
