//! Catalog apps and installing them.

use laravel::prelude::*;

use crate::http::handlers::{app_installs, apps, s3_installs};

pub fn routes(route: &mut Router) {
    route.get("/apps", apps::index);
    route.get("/apps/{app}", apps::show);
    route.post("/apps/garage/installs", s3_installs::store);
    route.delete("/apps/garage/installs/{s3_destination}", s3_installs::destroy);
    route.post("/apps/{app}/installs", app_installs::store);
}
