use hub_ops::{ImageRemoval, is_valid_name};
use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;
use laravel::task;

use crate::config::hub::Hub;
use crate::support::backups::human_size;
use crate::support::machines::{self, Machine};
use crate::support::rollbacks;

/// The images the owner ticked, by ID. Nothing is ever deleted that isn't in this list.
#[laravel::input]
#[validate(authenticated)]
pub struct Cleanup {
    #[validate(required, max_items(200), distinct, each(required, max_length(128)))]
    pub images: Vec<String>,
}

/// Deletes the ticked images one by one and never by force. What may go is worked out again
/// first, because the page may be hours old.
pub async fn store(
    hub: Section<Hub>,
    Params(server): Params<String>,
    Valid(form): Valid<Cleanup>,
) -> laravel::Result<Redirect> {
    let machine = Machine::find(&server, &hub).await?;
    let server_id = machine.server_id().await?;
    laravel::abort_unless(form.images.iter().all(|id| is_valid_name(id)), 422)?;

    if machine.is_busy().await? {
        inertia::flash(
            "error",
            format!(
                "Nothing deleted: a deploy, restore or removal is running on {}. Try again once it is done.",
                machine.name
            ),
        )?;
        return Ok(Redirect::back());
    }

    let found = machines::answer(async { task::try_join!(machine.engine.images(), machine.engine.details()) });
    let (images, containers) = match found.await {
        Ok(found) => found,
        Err(error) => {
            inertia::flash("error", format!("Nothing deleted on {}: {error}", machine.name))?;
            return Ok(Redirect::back());
        }
    };

    let mut stopped = false;
    let mut deleted = 0;
    let mut freed = 0;
    let mut kept = Vec::new();
    for id in &form.images {
        // Gone already is what was asked for...
        let Some(image) = images.iter().find(|image| image.id == *id) else {
            continue;
        };
        let name = image.tags.first().map_or(&id[..id.len().min(12)], String::as_str);
        // A deploy that started since may have just built this one...
        if machine.is_busy().await? {
            stopped = true;
            break;
        }
        // ...and one that ended since may have made it what a rollback needs.
        let for_rollbacks = rollbacks::kept_images(server_id).await?;
        let reason = image
            .kept_because(&containers, machine.is_hub())
            .or_else(|| rollbacks::kept_because(&for_rollbacks, id));
        if let Some(reason) = reason {
            kept.push(format!("{name}: {reason}"));
            continue;
        }

        match machine.engine.remove_image(id).await {
            Ok(ImageRemoval::Removed) => {
                deleted += 1;
                freed += image.size;
                rollbacks::forget_image(server_id, id).await?;
            }
            Ok(ImageRemoval::Missing) => {}
            Ok(ImageRemoval::Kept(reason)) => kept.push(format!("{name}: {reason}")),
            Err(error) => {
                kept.push(format!("{name}: {error}"));
                break;
            }
        }
    }

    report(&machine, deleted, freed, &kept, stopped)?;

    Ok(Redirect::back())
}

fn report(machine: &Machine, deleted: usize, freed: u64, kept: &[String], stopped: bool) -> laravel::Result<()> {
    let images = |count: usize| {
        if count == 1 {
            "1 image".to_owned()
        } else {
            format!("{count} images")
        }
    };
    let mut done = match deleted {
        0 => format!("Nothing deleted on {}.", machine.name),
        // Layers that other images share stay on the disk.
        _ => format!(
            "Deleted {} on {}, up to {} freed.",
            images(deleted),
            machine.name,
            human_size(freed)
        ),
    };

    if stopped {
        done.push_str(
            " Stopped there, because a deploy, restore or removal started. Clean up the rest once it is done.",
        );
    }

    if kept.is_empty() && !stopped {
        inertia::flash("toast", done)?;
    } else if kept.is_empty() {
        inertia::flash("error", done)?;
    } else {
        inertia::flash(
            "error",
            format!("{done} Kept {}: {}", images(kept.len()), kept.join(" ")),
        )?;
    }

    Ok(())
}
