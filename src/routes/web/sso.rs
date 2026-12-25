//! Authentik, and what a service or a domain uses it for.

use laravel::prelude::*;

use crate::http::handlers::{outposts, service_domain_guards, service_sign_ins, sso, sso_wirings};

pub fn routes(route: &mut Router) {
    route.get("/sso", sso::show);
    route.post("/sso", sso::store);
    route.put("/sso/{service}", sso::update);
    route.post("/sso/{service}/wirings", sso_wirings::store);
    route.delete("/sso-wirings/{sso_wiring}", sso_wirings::destroy);
    route.post("/sso/{service}/outposts", outposts::store);
    route.delete("/outposts/{outpost}", outposts::destroy);
    route.put("/service-domains/{service_domain}/guard", service_domain_guards::update);
    route.post("/services/{service}/sign-in", service_sign_ins::store);
    route.delete("/services/{service}/sign-in", service_sign_ins::destroy);
}
