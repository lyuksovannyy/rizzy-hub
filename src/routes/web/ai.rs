//! AI agents on the servers.

use laravel::prelude::*;

use crate::http::handlers::{
    agent_harnesses, agent_instances, agent_mains, agent_pairings, agent_setups, agent_sign_ins, agents,
};

pub fn routes(route: &mut Router) {
    route.get("/ai", agents::index);
    route.post("/ai/pairings", agent_pairings::store);
    route.post("/ai/setup", agent_setups::store);
    route.put("/ai/harnesses", agent_harnesses::update);
    route.post("/ai/servers/{server}/instance", agent_instances::store);
    route.delete("/ai/servers/{server}/instance", agent_instances::destroy);
    route.put("/ai/servers/{server}/main", agent_mains::update);
    route.post("/ai/servers/{server}/sign-in", agent_sign_ins::store);
}
