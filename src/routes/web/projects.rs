//! Projects, their services and their databases.

use laravel::http::middleware::LimitBody;
use laravel::prelude::*;

use crate::http::handlers::{
    database_deployments, database_dumps, database_versions, databases, deployment_cancels, deployment_settings,
    deployments, image_checks, image_updates, operation_logs, projects, search_index, service_compose_edits,
    service_databases, service_deployments, service_details, service_domains, service_files, service_git_sources,
    service_port_checks, service_rollbacks, service_stops, service_text_drafts, services,
};

pub fn routes(route: &mut Router) {
    route.get("/search", search_index::show);
    route.get("/projects", projects::index);
    route.post("/projects", projects::store);
    route.get("/projects/{project}", projects::show);
    route.put("/projects/{project}", projects::update);
    route.delete("/projects/{project}", projects::destroy);
    route.post("/projects/{project}/services", services::store);
    route.get("/services/{service}", services::show);
    route.put("/services/{service}", services::update);
    route.delete("/services/{service}", services::destroy);
    route.put("/services/{service}/details", service_details::update);
    route.post("/services/{service}/deployments", service_deployments::store);
    route.get("/deployments", deployments::index);
    route.get("/deployments/{deployment}/log", operation_logs::deployment);
    route.get("/deployments/{deployment}/snapshot", deployments::snapshot);
    route.post("/deployments/{deployment}/cancels", deployment_cancels::store);
    route.post("/deployments/{deployment}/settings", deployment_settings::store);
    route.get("/deployments/{deployment}/rollback", service_rollbacks::show);
    route.post("/deployments/{deployment}/rollbacks", service_rollbacks::store);
    route.put("/services/{service}/git-source", service_git_sources::update);
    route.delete("/services/{service}/git-source", service_git_sources::destroy);
    route.get("/services/{service}/files", service_files::index);
    route.get("/services/{service}/files/{*path}", service_files::show);
    route.put("/services/{service}/files/{*path}", service_files::update);
    route.delete("/services/{service}/files/{*path}", service_files::destroy);
    route.post("/services/{service}/stops", service_stops::store);
    route.post("/services/{service}/image-checks", image_checks::store);
    route.post("/services/{service}/image-updates", image_updates::store);
    route.post("/services/{service}/domains", service_domains::store);
    route.get("/services/{service}/port-checks", service_port_checks::index);
    route.put("/service-domains/{service_domain}", service_domains::update);
    route.delete("/service-domains/{service_domain}", service_domains::destroy);
    route.post("/services/{service}/databases", service_databases::store);
    route.post("/services/{service}/compose-edits", service_compose_edits::store);
    route
        .post("/services/{service}/text-drafts", service_text_drafts::store)
        .middleware(LimitBody::megabytes(1));
    route.get("/database-engines/{engine}/versions", database_versions::show);
    route.get("/databases/{database}", databases::show);
    route.delete("/databases/{database}", databases::destroy);
    route.post("/databases/{database}/deployments", database_deployments::store);
    route.get("/databases/{database}/dump", database_dumps::show);
}
