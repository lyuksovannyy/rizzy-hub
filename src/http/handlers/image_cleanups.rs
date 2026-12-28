use hub_ops::is_valid_name;
use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::support::backups::human_size;
use crate::support::cleanups::{self, Removal};
use crate::support::machines::Machine;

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

    match cleanups::remove_images(&machine, &form.images).await? {
        Ok(removal) => report(&machine, removal)?,
        Err(error) => inertia::flash("error", format!("Nothing deleted on {}: {error}", machine.name))?,
    }

    Ok(Redirect::back())
}

fn report(machine: &Machine, removal: Removal) -> laravel::Result<()> {
    let Removal {
        deleted,
        freed,
        mut kept,
        refused,
        stopped,
    } = removal;
    kept.extend(refused);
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
