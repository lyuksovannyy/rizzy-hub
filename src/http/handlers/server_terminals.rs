use laravel::inertia::{self, Page, props};

use crate::models::Server;

pub async fn show(server: Server) -> Page {
    let tmux_missing = server.preflight_report().is_some_and(|preflight| {
        preflight
            .checks
            .iter()
            .any(|c| c.key == "tmux" && c.status != hub_ops::CheckStatus::Ok)
    });

    inertia::render("Servers/Terminal", props! { server, tmuxMissing => tmux_missing })
}
