use hub_ops::proxy::{Protocol, Scope};
use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::config::hub::Hub;
use crate::models::Proxy;
use crate::support::proxies::{self, Attachment, Target};

#[laravel::input]
#[validate(authenticated)]
pub struct NewRoute {
    #[validate(required, max_length(253))]
    pub hostname: String,
    #[validate(required, one_of("http", "tcp", "udp"))]
    pub protocol: String,
    #[validate(one_of("public", "lan"))]
    pub scope: Option<String>,
    /// Where the proxy's server reaches it; 127.0.0.1 when left empty.
    #[validate(max_length(15))]
    pub target_host: Option<String>,
    #[validate(required, min_value(1), max_value(65535))]
    pub port: i64,
    /// Raw routes only; defaults to `port`.
    #[validate(min_value(1), max_value(65535))]
    pub public_port: Option<i64>,
    #[serde(default)]
    pub target_https: bool,
    #[serde(default)]
    pub proxied: bool,
}

/// Routes a domain to something already running that the hub doesn't manage, such as a
/// Docker container or a system service on the proxy's server.
pub async fn store(hub: Section<Hub>, proxy: Proxy, Valid(form): Valid<NewRoute>) -> laravel::Result<Redirect> {
    let target_host = form.target_host.as_deref().map(str::trim).filter(|h| !h.is_empty());
    let Ok(address) = target_host.unwrap_or("127.0.0.1").parse() else {
        invalid!(target_host => "Use an IPv4 address the proxy's server reaches, such as 127.0.0.1.");
    };
    let scope = form.scope.as_deref().and_then(Scope::parse).unwrap_or(Scope::Public);
    let route = Attachment {
        hostname: &form.hostname,
        protocol: Protocol::parse(&form.protocol).unwrap_or(Protocol::Http),
        scope,
        port: form.port,
        public_port: form.public_port,
        srv_service: None,
        proxied: form.proxied,
    };
    let target = Target::Outside {
        address,
        https: form.target_https,
    };
    let (report, failed) = proxies::attach(&hub, target, proxy, route).await?;
    inertia::flash(if failed { "error" } else { "toast" }, report)?;

    Ok(Redirect::back())
}
