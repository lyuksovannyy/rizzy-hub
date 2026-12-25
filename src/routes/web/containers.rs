//! Containers, images and volumes on any machine.

use laravel::prelude::*;

use crate::http::handlers::{container_actions, container_logs, containers};

pub fn routes(route: &mut Router) {
    route.get("/containers", containers::index);
    route.get("/containers/{server}/{name}/logs", container_logs::show);
    route.post("/containers/{server}/{name}/actions", container_actions::store);
}
