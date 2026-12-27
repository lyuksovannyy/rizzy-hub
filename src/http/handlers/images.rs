use hub_ops::{Display, Image};
use laravel::config::Section;
use laravel::inertia::{self, Page, Props};
use laravel::prelude::*;
use laravel::task;
use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::json;

use crate::config::hub::Hub;
use crate::support::displays::Displays;
use crate::support::machines::{self, Machine, Owner, Owners};
use crate::support::rollbacks;

/// An untagged image younger than this may belong to a build that is still being worked on.
const SETTLED_AFTER_HOURS: i64 = 24;

#[derive(Serialize)]
struct Row {
    #[serde(flatten)]
    image: Image,
    used_by: Vec<User>,
    /// Why it can't be deleted; the cleanup leaves it out.
    kept: Option<String>,
    /// Ticked in the cleanup to begin with: untagged, unused and not from today.
    leftover: bool,
}

/// A container made from the image.
#[derive(Serialize)]
struct User {
    container: String,
    display: Display,
    owner: Option<Owner>,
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

    Ok(inertia::render("Containers/Images", props))
}

async fn rows(machine: &Machine) -> laravel::Result<serde_json::Value> {
    let displays = Displays::load().await?;
    let owners = Owners::load(&displays).await?;
    let for_rollbacks = rollbacks::kept_images(machine.server_id().await?).await?;
    let found = machines::answer(async {
        // Images first: a container started in between makes one look unused, not used, and
        // the deletion asks again.
        task::try_join!(machine.engine.images(), machine.engine.details())
    });

    Ok(match found.await {
        Ok((images, containers)) => {
            let settled = laravel::now().timestamp() - SETTLED_AFTER_HOURS.hours();
            let rows: Vec<Row> = images
                .into_iter()
                .map(|image| {
                    let kept = image
                        .kept_because(&containers, machine.is_hub())
                        .or_else(|| rollbacks::kept_because(&for_rollbacks, &image.id));
                    let old = image
                        .created
                        .as_deref()
                        .and_then(|created| created.parse::<Timestamp>().ok())
                        .is_some_and(|created| created < settled);

                    Row {
                        leftover: kept.is_none() && image.tags.is_empty() && old,
                        kept,
                        used_by: containers
                            .iter()
                            .filter(|container| container.image_id == image.id)
                            .map(|container| User {
                                container: container.name.clone(),
                                display: displays.of(&container.name, &container.image, &container.labels),
                                owner: owners.of(&container.name, &container.labels),
                            })
                            .collect(),
                        image,
                    }
                })
                .collect();
            json!({ "rows": rows, "error": null })
        }
        Err(error) => json!({ "rows": [], "error": error }),
    })
}
