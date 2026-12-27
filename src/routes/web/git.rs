//! Git providers and their repositories.

use laravel::prelude::*;

use crate::http::handlers::{git_files, git_providers, git_repositories};

pub fn routes(route: &mut Router) {
    route.get("/git", git_providers::index);
    route.post("/git", git_providers::store);
    route.delete("/git/{git_provider}", git_providers::destroy);
    route.get("/git/{git_provider}/repositories", git_repositories::index);
    route.get("/git-files", git_files::index);
}
