//! Containers, images and volumes on any machine.

use laravel::prelude::*;

use crate::http::handlers::{
    container_actions, container_log_streams, container_logs, container_terminals, containers, image_cleanups, images,
    terminal_sockets, volumes,
};

pub fn routes(route: &mut Router) {
    route.get("/containers", containers::index);
    route.get("/containers/{server}/{name}/logs", container_logs::show);
    route.get("/containers/{server}/{name}/logs/stream", container_log_streams::show);
    route.get("/containers/{server}/{name}/terminal", container_terminals::show);
    route.get(
        "/containers/{server}/{name}/terminal/socket",
        terminal_sockets::container,
    );
    route.post("/containers/{server}/{name}/actions", container_actions::store);

    route.get("/images", images::index);
    route.post("/images/{server}/cleanups", image_cleanups::store);

    route.get("/volumes", volumes::index);
    route.delete("/volumes/{server}/{volume}", volumes::destroy);
}
