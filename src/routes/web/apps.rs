//! Catalog apps and installing them.

use laravel::prelude::*;

use crate::http::handlers::{app_installs, apps};

pub fn routes(route: &mut Router) {
    route.get("/apps", apps::index);
    route.get("/apps/{app}", apps::show);
    route.post("/apps/{app}/installs", app_installs::store);
}
