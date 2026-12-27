use hub_ops::proxy::Scope;
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::models::{Proxy, Server, Service, ServiceDomain};
use crate::support::{dns, port_pairs, proxies, routing};

#[laravel::query]
pub struct Asked {
    /// The machine the name will lead to: `local`, or a server's UUID.
    pub server: Option<String>,
    /// The service it will lead to, whose published ports are offered.
    pub service: Option<String>,
    /// The domain being edited, when the hub keeps no DNS record for it.
    pub domain: Option<String>,
}

/// What a host name field offers and refuses: the added domains, the names that are taken with who
/// has them, and which proxy would serve a name of each reach. Asked for when a dialog opens.
pub async fn index(Query(asked): Query<Asked>) -> laravel::Result<Json<Value>> {
    let added = dns::added_domains().await?;
    let serving = match asked.server.as_deref() {
        Some(server) => serving(server).await?,
        None => Value::Null,
    };
    let ports = match asked.service.as_deref() {
        Some(service) => {
            let Some(service) = Service::by_uuid(service).await? else {
                laravel::abort!(404);
            };
            port_pairs::published_by(&service).await?.unwrap_or_default()
        }
        None => Vec::new(),
    };
    let lacks_record = match asked.domain.as_deref() {
        Some(domain) => match ServiceDomain::by_uuid(domain).await? {
            Some(domain) => proxies::lacks_record(&domain).await?,
            None => laravel::abort!(404),
        },
        None => false,
    };

    Ok(Json(json!({
        "domains": added.domains,
        "unread": added.unread,
        "claims": routing::claims().await?,
        "local_dns": Proxy::query().filter(Proxy::dns.eq(true)).exists().await?,
        "serving": serving,
        "ports": ports.iter().filter(|port| port.is_reached()).map(ToString::to_string).collect::<Vec<_>>(),
        "lacks_record": lacks_record,
    })))
}

async fn serving(server: &str) -> laravel::Result<Value> {
    let server_id = match server {
        "local" => None,
        uuid => match Server::by_uuid(uuid).await? {
            Some(server) => server.placement(),
            None => laravel::abort!(404),
        },
    };
    let machine = Server::machine(server_id).await?;
    let in_reach = machine.as_ref().and_then(Server::wireguard_ip).is_some();
    let mut serving = json!({});
    for scope in [Scope::Public, Scope::Lan, Scope::Internal] {
        if !in_reach {
            serving[scope.slug()] = json!({ "problem": proxies::OFF_THE_NETWORK });
            continue;
        }
        serving[scope.slug()] = match routing::proxy_for(server_id, None, "", scope).await? {
            Ok(proxy) => {
                let mut answer = json!({ "server": Server::find_or_fail(proxy.server_id).await?.name });
                if scope == Scope::Lan {
                    answer["on_lan"] = json!(proxies::is_on_lan(&proxy).await?);
                }
                answer
            }
            Err(problem) => json!({ "problem": problem }),
        };
    }

    Ok(serving)
}
