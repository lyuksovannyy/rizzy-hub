//! Authentik, and what a service or a domain uses it for.

use laravel::prelude::*;

use crate::http::handlers::{service_domain_guards, service_sign_ins, sso, sso_admins};

pub fn routes(route: &mut Router) {
    route.get("/sso", sso::show);
    route.post("/sso", sso::store);
    route.post("/sso/{service}/admin", sso_admins::store);
    route.put("/service-domains/{service_domain}/guard", service_domain_guards::update);
    route.post("/services/{service}/sign-in", service_sign_ins::store);
    route.delete("/services/{service}/sign-in", service_sign_ins::destroy);
}
