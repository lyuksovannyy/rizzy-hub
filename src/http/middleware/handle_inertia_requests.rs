use laravel::inertia::{self, Props, props};
use laravel::prelude::*;
use serde_json::json;

use crate::config::hub::Hub;
use crate::models::User;
use crate::support::unlock;

pub struct HandleInertiaRequests;

impl inertia::Middleware for HandleInertiaRequests {
    async fn share(&self, request: &Request) -> laravel::Result<Props> {
        let user: Option<User> = request.user().await?;
        let session = request.session().ok();
        let config = laravel::config();
        let hub = config.section::<Hub>();

        let unlocked_until =
            session.and_then(|session| unlock::active_until(session, request.cookie(unlock::COOKIE).as_deref(), hub));

        Ok(props! {
            name => config.app.name.clone(),
            auth => user.map(|user| json!({ "id": user.id, "name": user.name, "email": user.email })),
            unlockedUntil => unlocked_until,
            status => session.and_then(|session| session.get::<String>("status")),
        })
    }

    fn configure(&self, config: inertia::Config) -> inertia::Config {
        config.encrypt_history(true)
    }

    fn error_page(&self) -> Option<&str> {
        Some("Error")
    }
}
