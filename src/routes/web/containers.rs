//! Containers, images and volumes on any machine.

use laravel::http::middleware::{LimitBody, LimitUploads, Timeout};
use laravel::prelude::*;

use crate::http::handlers::{
    container_actions, container_log_streams, container_logs, container_terminals, containers, image_cleanups, images,
    terminal_sockets, volume_file_contents, volume_file_downloads, volume_files, volume_terminals, volumes,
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
    route.get("/volumes/{server}/{volume}/files", volume_files::index);
    route
        .post("/volumes/{server}/{volume}/files", volume_files::store)
        .middleware(LimitUploads::megabytes(volume_files::MOST_UPLOADED))
        .middleware(Timeout::none());
    route.put("/volumes/{server}/{volume}/files", volume_files::update);
    route
        .delete("/volumes/{server}/{volume}/files", volume_files::destroy)
        .middleware(Timeout::none());
    route.get("/volumes/{server}/{volume}/files/content", volume_file_contents::show);
    route
        .put("/volumes/{server}/{volume}/files/content", volume_file_contents::update)
        // As JSON a character can take six.
        .middleware(LimitBody::megabytes(7));
    route.get("/volumes/{server}/{volume}/files/download", volume_file_downloads::show);
    route.get("/volumes/{server}/{volume}/terminal", volume_terminals::show);
    route.get("/volumes/{server}/{volume}/terminal/socket", terminal_sockets::volume);
}
