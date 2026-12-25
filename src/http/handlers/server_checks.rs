use laravel::config::Section;
use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::Server;

/// Runs the read-only preflight over SSH and stores the result.
pub async fn store(hub: Section<Hub>, mut server: Server) -> laravel::Result<Redirect> {
    match hub_ops::setup::preflight(&server.ssh(&hub), server.runtime_kind()).await {
        Ok(preflight) => {
            let status = if preflight.is_ready() {
                "ready"
            } else {
                "needs-attention"
            };
            update!(server {
                status,
                status_detail: None::<String>,
                preflight: serde_json::to_string(&preflight)?,
                checked_at: laravel::now(),
            })
            .await?;
        }
        Err(error) => {
            update!(server {
                status: "unreachable",
                status_detail: Some(error.to_string()),
                checked_at: laravel::now(),
            })
            .await?;
            inertia::flash("error", error.to_string())?;
        }
    }

    Ok(Redirect::back())
}
