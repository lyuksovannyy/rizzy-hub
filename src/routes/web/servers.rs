//! Servers, their setup and their terminals.

use laravel::prelude::*;

use crate::http::handlers::{
    local_servers, server_checks, server_details, server_restores, server_setups, server_terminals, servers,
    terminal_sockets,
};

pub fn routes(route: &mut Router) {
    route.get("/servers", servers::index);
    route.post("/servers", servers::store);
    route.post("/servers/local", local_servers::store);
    route.get("/servers/{server}", servers::show);
    route.put("/servers/{server}", servers::update);
    route.delete("/servers/{server}", servers::destroy);
    route.put("/servers/{server}/details", server_details::update);
    route.post("/servers/{server}/checks", server_checks::store);
    route.post("/servers/{server}/setups", server_setups::store);
    route.get("/servers/{server}/terminal", server_terminals::show);
    route.get("/servers/{server}/terminal/socket", terminal_sockets::show);
    route.post("/servers/{server}/restores", server_restores::store);
}
