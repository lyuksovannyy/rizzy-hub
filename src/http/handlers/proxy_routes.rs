use hub_ops::proxy::{self as proxy_ops, Protocol, Upstream};
use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::config::hub::Hub;
use crate::http::handlers::service_domains::Rules;
use crate::models::Proxy;
use crate::support::proxies::{self, Attachment, NameFor, Target};

#[laravel::input]
#[validate(authenticated)]
pub struct NewRoute {
    #[validate(required, max_length(253))]
    pub hostname: String,
    #[validate(required, one_of("http", "tcp", "udp"))]
    pub protocol: String,
    /// Where the proxy's server reaches it: `127.0.0.1:8443`, `[fd00::5]:8443`, or a name such
    /// as `nas.lan`, whose port may be left out on HTTPS routes.
    #[validate(required, max_length(261))]
    pub target: String,
    /// Raw routes only; defaults to the target's port.
    #[validate(min_value(1), max_value(65535))]
    pub public_port: Option<i64>,
    #[serde(default)]
    pub target_https: bool,
    #[serde(default)]
    pub proxied: bool,
    /// As in `service_domains::NewDomain`.
    #[serde(default)]
    #[validate(max_items(20), each(max_length(64)))]
    pub middlewares: Vec<String>,
    #[validate(max_length(36))]
    pub authentik: Option<String>,
}

/// Routes a domain to something already running that the hub doesn't manage, such as a
/// Docker container or a system service on the proxy's server.
pub async fn store(hub: Section<Hub>, proxy: Proxy, Valid(form): Valid<NewRoute>) -> laravel::Result<Redirect> {
    let protocol = Protocol::parse(&form.protocol).unwrap_or(Protocol::Http);
    let (address, port) = parse_target(&form.target, protocol, form.target_https)?;
    let hostname = proxies::check_new_name(&form.hostname, NameFor::OutsideRoute(&proxy)).await?;
    let (picks, guard) = Rules {
        middlewares: &form.middlewares,
        authentik: form.authentik.as_deref(),
        proxied: form.proxied,
    }
    .of_new(&hub, &proxy, &hostname, protocol)
    .await?;
    let route = Attachment {
        hostname: &hostname,
        protocol,
        scope: proxies::scope_for(&hostname),
        port,
        container_port: None,
        public_port: form.public_port,
        srv_service: None,
        proxied: form.proxied,
        managed: false,
        middlewares: &picks,
        guard,
    };
    let target = Target::Outside {
        address: &address,
        https: form.target_https,
    };
    // Boxed: the whole way to a proxy and back fills a stack.
    let (report, failed) = Box::pin(proxies::attach(&hub, target, proxy, route)).await?;
    inertia::flash(if failed { "error" } else { "toast" }, report)?;

    Ok(Redirect::back())
}

/// Where an outside route leads, with the port an HTTPS route may leave out.
pub(super) fn parse_target(target: &str, protocol: Protocol, https: bool) -> laravel::Result<(Upstream, i64)> {
    let Some((address, port)) = proxy_ops::parse_target(target) else {
        invalid!(target => "Use an address with its port, such as 127.0.0.1:8443 or [fd00::5]:8443, or a name such as nas.lan.");
    };
    let port = match (port, &address, protocol) {
        (Some(port), ..) => port,
        (None, Upstream::Name(_), Protocol::Http) if https => 443,
        (None, Upstream::Name(_), Protocol::Http) => 80,
        (None, Upstream::Ip(_), _) => invalid!(target => "Add the port to the address, such as 127.0.0.1:8443."),
        (None, Upstream::Name(_), _) => invalid!(target => "Raw routes need the port, such as nas.lan:25565."),
    };

    Ok((address, i64::from(port)))
}
