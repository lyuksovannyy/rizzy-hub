use laravel::inertia::{self, Page, props};

use crate::models::Server;

pub async fn show(server: Server) -> Page {
    // None until a check looked for it...
    let tmux = server.preflight_report().and_then(|preflight| {
        preflight
            .checks
            .iter()
            .find(|check| check.key == "tmux")
            .map(|check| check.status == hub_ops::CheckStatus::Ok)
    });

    inertia::render("Servers/Terminal", props! { server, tmux })
}
