//! Containers, images and volumes on any machine.

use laravel::prelude::*;

use crate::http::handlers::{container_actions, container_log_streams, container_logs, containers};

pub fn routes(route: &mut Router) {
    route.get("/containers", containers::index);
    route.get("/containers/{server}/{name}/logs", container_logs::show);
    route.get("/containers/{server}/{name}/logs/stream", container_log_streams::show);
    route.post("/containers/{server}/{name}/actions", container_actions::store);
}
