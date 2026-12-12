use laravel::config::Section;
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::{Server, Service};

#[laravel::input]
#[validate(authenticated)]
pub struct NewServer {
    #[validate(required, max_length(100))]
    pub name: String,
    #[validate(required, max_length(255), regex("^[A-Za-z0-9][A-Za-z0-9._:-]*$"))]
    pub host: String,
    #[validate(min_value(1), max_value(65535))]
    pub port: Option<i64>,
    #[validate(required, max_length(32), regex("^[a-z_][a-z0-9_-]*$"))]
    pub username: String,
}

pub async fn index() -> laravel::Result<Page> {
    let servers = Server::query().order_by(Server::name.asc()).get().await?;

    Ok(inertia::render("Servers/Index", props! { servers }))
}

/// Adds a server and creates its own SSH key; the person then adds the public key on the server.
pub async fn store(hub: Section<Hub>, Valid(form): Valid<NewServer>) -> laravel::Result<Redirect> {
    let mut server = create!(Server {
        name: &form.name,
        host: &form.host,
        port: form.port.unwrap_or(22),
        username: &form.username,
        public_key: "",
    })
    .await?;

    let public_key = hub_ops::generate_key(&Server::key_path(&hub, server.id))
        .await
        .map_err(|error| laravel::Error::msg(error.to_string()))?;
    update!(server { public_key }).await?;

    Ok(redirect!(show, &server))
}

pub async fn show(server: Server) -> Page {
    let preflight = server.preflight_report();

    inertia::render("Servers/Show", props! { server, preflight })
}

pub async fn destroy(hub: Section<Hub>, server: Server) -> laravel::Result<Redirect> {
    if Service::query()
        .filter(Service::server_id.eq(server.id))
        .exists()
        .await?
    {
        inertia::flash("error", "Services are deployed on this server. Remove them first.")?;
        return Ok(Redirect::back());
    }

    let key = Server::key_path(&hub, server.id);
    let _ = tokio::fs::remove_file(&key).await;
    let _ = tokio::fs::remove_file(key.with_extension("pub")).await;

    server.delete().await?;

    Ok(redirect!(index))
}
