use hub_ops::{Podman, Service, host};
use laravel::auth::Authenticated;
use laravel::inertia::{self, Page, props};
use serde_json::json;

use crate::models::{Bookmark, Panel, Server, User};

/// The startpage: what a New Tab shows after login, before any unlock. Read-only by design.
#[laravel::auth::page(home)]
pub async fn show(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    let bookmarks = Bookmark::query()
        .filter(Bookmark::user_id.eq(user.id))
        .order_by(Bookmark::category.asc())
        .order_by(Bookmark::position.asc())
        .order_by(Bookmark::id.asc())
        .get()
        .await?;
    let panels = Panel::query()
        .filter(Panel::user_id.eq(user.id))
        .order_by(Panel::id.asc())
        .get()
        .await?;
    let servers: Vec<_> = Server::query()
        .order_by(Server::name.asc())
        .get()
        .await?
        .into_iter()
        .map(|s| json!({ "uuid": s.uuid, "name": s.name, "host": s.host, "status": s.status, "checkedAt": s.checked_at }))
        .collect();

    let (services, services_error) = match Podman::local().containers().await {
        Ok(containers) => (
            containers.iter().filter_map(|c| c.service()).collect::<Vec<Service>>(),
            None,
        ),
        Err(error) => (Vec::new(), Some(error.to_string())),
    };

    Ok(inertia::render(
        "Home",
        props! {
            bookmarks,
            panels,
            servers,
            services,
            servicesError => services_error,
            host => host::stats().await,
            searchUrl => user.search_template().to_owned(),
            widgets => user.widgets(),
            note => user.home_note.clone(),
        },
    ))
}
