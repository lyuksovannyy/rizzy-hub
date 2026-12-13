use laravel::inertia::{self, Page, props};
use serde::Serialize;

use crate::models::{AgentInstance, Server, Service};
use crate::support::agents;

#[derive(Serialize)]
struct Row {
    server: Server,
    instance: Option<Instance>,
}

#[derive(Serialize)]
struct Instance {
    #[serde(flatten)]
    instance: AgentInstance,
    service: Service,
    address: Option<String>,
}

/// Every server with its T3 Code: installed ones first, then the rest.
pub async fn index() -> laravel::Result<Page> {
    let mut rows = Vec::new();
    for server in Server::query().order_by(Server::name.asc()).get().await? {
        let instance = match AgentInstance::for_server(&server).await? {
            Some(instance) => {
                let service = Service::find_or_fail(instance.service_id).await?;
                Some(Instance {
                    address: agents::browser_address(&service).await?,
                    instance,
                    service,
                })
            }
            None => None,
        };
        rows.push(Row { server, instance });
    }
    rows.sort_by_key(|row| row.instance.is_none());

    Ok(inertia::render("Ai", props! { servers => rows }))
}
