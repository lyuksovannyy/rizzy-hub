use laravel::http::middleware::Throttle;
use laravel::prelude::*;
use serde_json::json;

use crate::http::handlers::git_webhooks;

pub fn routes(route: &mut Router) {
    route.get("/version", async || {
        Json(json!({ "hub": env!("CARGO_PKG_VERSION"), "laravel": laravel::VERSION }))
    });

    route
        .post("/git/webhooks/{service}", git_webhooks::store)
        .middleware(Throttle::per_minute(30));
}
