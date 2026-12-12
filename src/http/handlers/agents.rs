use hub_ops::Podman;
use laravel::auth::Authenticated;
use laravel::config::Section;
use laravel::inertia::{self, Page, props};

use crate::config::hub::Hub;
use crate::models::User;
use crate::support::agents;

/// The AI workspace: this account's T3 Code, embedded.
pub async fn show(hub: Section<Hub>, Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    let (container, error) = match agents::find(&Podman::local(), &user).await {
        Ok(container) => (container, None),
        Err(error) => (None, Some(error.to_string())),
    };

    Ok(inertia::render(
        "Ai",
        props! {
            container,
            error,
            url => agents::browser_url(&user, &hub),
            image => hub.t3_image.clone(),
            version => hub.t3_version.clone(),
        },
    ))
}
