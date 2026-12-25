use laravel::inertia::{self, Page, props};
use serde::Serialize;

use crate::models::{AgentInstance, Server, Service};
use crate::support::{agents, catalog, harnesses};

#[derive(Serialize)]
struct HarnessChoice {
    key: &'static str,
    name: &'static str,
    chosen: bool,
}

#[derive(Serialize)]
struct Row {
    server: Server,
    instance: Option<Instance>,
    /// Why T3 Code can't go on it.
    unfit: Option<String>,
}

#[derive(Serialize)]
struct Instance {
    #[serde(flatten)]
    instance: AgentInstance,
    service: Service,
    address: Option<String>,
}

/// Every server with its T3 Code, installed ones first, and the coding agents they carry.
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
        rows.push(Row {
            unfit: catalog::unfit(&catalog::T3_CODE, Some(&server)),
            server,
            instance,
        });
    }
    rows.sort_by_key(|row| row.instance.is_none());

    let chosen = agents::chosen_harnesses().await?;
    let harnesses: Vec<HarnessChoice> = harnesses::ALL
        .iter()
        .map(|harness| HarnessChoice {
            key: harness.key,
            name: harness.name,
            chosen: chosen.contains(&harness.key),
        })
        .collect();

    Ok(inertia::render(
        "Ai",
        props! { servers => rows, harnesses => harnesses },
    ))
}
