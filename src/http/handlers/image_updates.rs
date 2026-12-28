use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::Service;
use crate::support::image_updates;

#[laravel::input]
#[validate(authenticated)]
pub struct Wanted {
    /// By their names in the Compose file.
    #[validate(required, max_items(50), distinct, each(required, max_length(128)))]
    pub services: Vec<String>,
}

/// Installs the newest images of these Compose services now, also what did not work before.
pub async fn store(hub: Section<Hub>, service: Service, Valid(form): Valid<Wanted>) -> laravel::Result<Redirect> {
    match image_updates::start(&hub, &service, &form.services).await? {
        Ok(_) => inertia::flash("toast", format!("Updating {}.", form.services.join(", ")))?,
        Err(reason) => inertia::flash("error", reason)?,
    }

    Ok(Redirect::back())
}
