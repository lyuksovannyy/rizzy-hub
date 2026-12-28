use hub_ops::proxy::{Protocol, Scope};
use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::{Sometimes, invalid};

use crate::config::hub::Hub;
use crate::http::handlers::proxy_routes::parse_target;
use crate::models::{Proxy, Server, Service, ServiceDomain};
use crate::support::authentik_setup::ReadyAuthentik;
use crate::support::guards::{self, Choice};
use crate::support::middlewares::{self, Pick, Setting};
use crate::support::port_pairs::{self, ServicePort};
use crate::support::proxies::{self, Attachment, Change, NameFor, Target};
use crate::support::{authentik, dns, proxy_ports, routing};

#[laravel::input]
#[validate(authenticated)]
pub struct NewDomain {
    /// Its ending decides the reach: .lan and .home stay on the LAN, .internal in WireGuard.
    #[validate(required, max_length(253))]
    pub hostname: String,
    #[validate(required, one_of("http", "tcp", "udp"))]
    pub protocol: String,
    /// The port the service publishes on its server and the one in its container, `8080:80`. One
    /// number means both.
    #[validate(required, max_length(11))]
    pub port: String,
    /// Raw services only; defaults to `port`.
    #[validate(min_value(1), max_value(65535))]
    pub public_port: Option<i64>,
    #[validate(max_length(32), regex("^[a-z0-9][a-z0-9-]*$"))]
    pub srv_service: Option<String>,
    #[serde(default)]
    pub proxied: bool,
    /// UUIDs, or `builtin:` and the key of a built-in one.
    #[serde(default)]
    #[validate(max_items(20), each(max_length(64)))]
    pub middlewares: Vec<String>,
    /// An Authentik install's service UUID, or empty for no sign-in in front.
    #[validate(max_length(36))]
    pub authentik: Option<String>,
}

/// What a form for a new name asks of its visitors.
pub(super) struct Rules<'a> {
    pub middlewares: &'a [String],
    pub authentik: Option<&'a str>,
    pub proxied: bool,
}

impl Rules<'_> {
    /// The middlewares and the sign-in, once all of it is certain to work.
    pub async fn of_new(
        self,
        hub: &Hub,
        proxy: &Proxy,
        hostname: &str,
        protocol: Protocol,
    ) -> laravel::Result<(Vec<Pick>, Option<ReadyAuthentik>)> {
        let picks = middlewares::picked(self.middlewares).await?;
        let guard = guards::asked_for(hub, proxy.id, protocol, None, self.authentik)
            .await?
            .and_then(Choice::authentik);
        let setting = Setting {
            hostname,
            protocol,
            managed: false,
            signs_in: guard.is_some(),
            proxied: self.proxied,
        };
        middlewares::check(&picks, &setting).await?;

        Ok((picks, guard))
    }
}

/// Attaches a domain: a proxy routes it to the service over WireGuard. Public names get DNS
/// records; .lan, .home and .internal ones are answered by the proxies' own DNS servers.
pub async fn store(hub: Section<Hub>, service: Service, Valid(form): Valid<NewDomain>) -> laravel::Result<Redirect> {
    if proxies::upstream(&service).await?.is_none() {
        invalid!(hostname => proxies::OFF_THE_NETWORK);
    }
    let hostname = proxies::check_new_name(&form.hostname, NameFor::Service(&service)).await?;
    let scope = proxies::scope_for(&hostname);
    let proxy = match routing::proxy_for(service.server_id, Some(&service), &hostname, scope).await? {
        Ok(proxy) => proxy,
        Err(problem) => invalid!(hostname => problem),
    };
    let protocol = Protocol::parse(&form.protocol).unwrap_or(Protocol::Http);
    let port = service_port(&service, &form.port, protocol).await?;
    let yielded = check_whose(&service, &port, protocol).await?;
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
        scope,
        port: i64::from(port.host),
        container_port: port.container,
        public_port: form.public_port,
        srv_service: form.srv_service.as_deref(),
        proxied: form.proxied,
        managed: false,
        middlewares: &picks,
        guard,
    };
    // Boxed: the whole way to a proxy and back fills a stack.
    let (report, failed) = Box::pin(proxies::attach(&hub, Target::Service(&service), proxy, route)).await?;
    inertia::flash(
        if failed { "error" } else { "toast" },
        with_notes(report, [port.missing, yielded]),
    )?;

    Ok(Redirect::back())
}

/// The typed port, held against what the service's Compose file publishes.
async fn service_port(service: &Service, typed: &str, protocol: Protocol) -> laravel::Result<ServicePort> {
    let Some(pair) = port_pairs::parse_pair(typed) else {
        invalid!(port => "Enter a port such as 8080, or a pair such as 8080:80.");
    };
    let published = port_pairs::published_by(service).await?;

    match port_pairs::settle(pair, published.as_deref(), protocol) {
        Ok(port) => Ok(port),
        Err(problem) => invalid!(port => problem),
    }
}

/// Refuses a port that leads to something else of the service's machine: that would answer under this
/// name, without whatever stands in front of its own. A service somebody stopped yields its port to the
/// one that replaces it; the answer says what happens if it comes back.
async fn check_whose(service: &Service, port: &ServicePort, protocol: Protocol) -> laravel::Result<Option<String>> {
    let Some(machine) = Server::machine(service.server_id).await? else {
        return Ok(None);
    };
    let protocol = match protocol {
        Protocol::Http => Protocol::Tcp,
        raw => raw,
    };
    // Boxed, as in `store`.
    let published = Box::pin(proxy_ports::published_on_wireguard(&machine)).await?;
    // What the saved Compose file says of the port is a wish. Of two that were deployed with it, the
    // later one has it: the other had to be stopped first.
    let holder = published
        .iter()
        .filter(|entry| entry.holds(protocol, port.host))
        .max_by_key(|entry| (!entry.stopped, entry.since));
    let Some(theirs) = holder.filter(|holder| holder.service != Some(service.id)) else {
        return Ok(None);
    };
    if !theirs.stopped {
        invalid!(port => format!("Port {} on {} belongs to {}.", port.host, machine.name, theirs.by));
    }

    Ok(Some(format!(
        "{by} used port {} on {} before it was stopped. If {by} is deployed there again, this name opens {by}.",
        port.host,
        machine.name,
        by = theirs.by
    )))
}

fn with_notes(report: String, notes: [Option<String>; 2]) -> String {
    std::iter::once(report)
        .chain(notes.into_iter().flatten())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The proxy a form names, if it names one.
async fn picked(uuid: Option<&str>) -> laravel::Result<Option<Proxy>> {
    let Some(uuid) = uuid else {
        return Ok(None);
    };
    match Proxy::by_uuid(uuid).await? {
        Some(proxy) => Ok(Some(proxy)),
        None => invalid!(proxy => "Pick a proxy."),
    }
}

#[laravel::input]
#[validate(authenticated)]
pub struct DomainEdit {
    /// Where an outside route is reached from. Without one it stays on its proxy, as a service's
    /// domain always does.
    #[validate(max_length(36))]
    pub proxy: Option<String>,
    /// As in `NewDomain`. An outside route has a `target` instead.
    #[validate(max_length(11))]
    pub port: Option<String>,
    #[validate(max_length(261))]
    pub target: Option<String>,
    #[serde(default)]
    pub target_https: bool,
    #[validate(min_value(1), max_value(65535))]
    pub public_port: Option<i64>,
    #[validate(max_length(32), regex("^[a-z0-9][a-z0-9-]*$"))]
    pub srv_service: Option<String>,
    #[serde(default)]
    pub proxied: bool,
    /// As in `NewDomain`, all of them. Left out, they stay: a form that doesn't know of them may not
    /// open a name.
    #[validate(max_items(20), each(max_length(64)))]
    pub middlewares: Sometimes<Vec<String>>,
    /// As in `NewDomain`. Left out, the sign-in stays as it is.
    #[validate(max_length(36))]
    pub authentik: Sometimes<Option<String>>,
}

/// Changes where a domain leads, which proxy serves it and who gets in, without taking it down. Its
/// name and protocol stay.
///
/// A name is at no moment more open than before and after: what limits it goes on first and comes
/// off last.
pub async fn update(
    hub: Section<Hub>,
    service_domain: ServiceDomain,
    Valid(form): Valid<DomainEdit>,
) -> laravel::Result<Redirect> {
    let asked = form.proxy.as_deref().filter(|_| service_domain.service_id.is_none());
    let proxy = match picked(asked).await? {
        Some(proxy) => proxy,
        None => Proxy::find_or_fail(service_domain.proxy_id).await?,
    };
    let hostname = service_domain.hostname.clone();
    let protocol = Protocol::parse(&service_domain.protocol).unwrap_or(Protocol::Http);
    let (mut container_port, mut note, mut yielded) = (None, None, None);
    let (address, port) = if let Some(service_id) = service_domain.service_id {
        let Some(typed) = form.port.as_deref() else {
            invalid!(port => "Enter the port the service publishes on its server.");
        };
        let service = Service::find_or_fail(service_id).await?;
        let port = service_port(&service, typed, protocol).await?;
        // Where it leads already is no reason to refuse a sign-in in front of it.
        if i64::from(port.host) != service_domain.port {
            yielded = check_whose(&service, &port, protocol).await?;
        }
        (container_port, note) = (port.container, port.missing);
        (None, i64::from(port.host))
    } else {
        let target = form.target.as_deref().unwrap_or_default();
        let (address, port) = parse_target(target, protocol, form.target_https)?;
        (Some(address), port)
    };
    let choice = match form.authentik.present() {
        Some(authentik) => {
            guards::asked_for(&hub, proxy.id, protocol, Some(&service_domain), authentik.as_deref()).await?
        }
        None => None,
    };
    let before = middlewares::of(service_domain.id).await?;
    let says_nothing = form.middlewares.is_missing();
    let picks = match form.middlewares.present() {
        Some(values) => middlewares::picked(values).await?,
        None => before.clone(),
    };
    let setting = Setting {
        hostname: &hostname,
        protocol,
        managed: service_domain.managed,
        signs_in: choice
            .as_ref()
            .map_or_else(|| service_domain.is_guarded(), Choice::signs_in),
        proxied: form.proxied,
    };
    middlewares::check(&picks, &setting).await?;
    // Rules about who gets in that a new sign-in takes the place of stay until that is written down.
    let replaced: Vec<Pick> = match &choice {
        Some(choice) if choice.signs_in() => {
            let gone = before.iter().filter(|rule| rule.is_access() && !picks.contains(rule));
            gone.cloned().collect()
        }
        _ => Vec::new(),
    };
    let id = service_domain.id;
    let change = Change {
        proxy,
        outside: address.map(|address| (address, form.target_https)),
        port,
        container_port,
        public_port: form.public_port,
        srv_service: form.srv_service,
        proxied: form.proxied,
        // Not the ones read above: somebody may have added one since.
        middlewares: (!says_nothing).then(|| picks.into_iter().chain(replaced.iter().cloned()).collect()),
    };
    let changed = proxies::change(&hub, service_domain, change).await?;
    let is_saved = changed.as_ref().is_none_or(|changed| changed.saved);
    let (mut report, mut failed) = changed
        .map(|changed| (changed.report, changed.failed))
        .unwrap_or_default();
    if let Some(choice) = choice.filter(|_| is_saved)
        && let Some(domain) = ServiceDomain::find(id).await?
    {
        let (said, missed) = Box::pin(guards::choose(&hub, domain, choice, &replaced)).await?;
        report = if report.is_empty() {
            said
        } else {
            format!("{report}\n{said}")
        };
        failed |= missed;
    }
    if report.is_empty() {
        report = format!("{hostname} already was as you set it.");
    }
    inertia::flash(
        if failed { "error" } else { "toast" },
        with_notes(report, [note, yielded]),
    )?;

    Ok(Redirect::back())
}

pub async fn destroy(hub: Section<Hub>, service_domain: ServiceDomain) -> laravel::Result<Redirect> {
    if service_domain.managed {
        inertia::flash(
            "error",
            format!(
                "{} is the service's own WireGuard name and goes only with the service.",
                service_domain.hostname
            ),
        )?;
        return Ok(Redirect::back());
    }
    if let Err(error) = dns::release_all(&service_domain.dns_owner()).await {
        inertia::flash(
            "error",
            format!("Couldn't remove its DNS records, so the domain stays: {error}"),
        )?;
        return Ok(Redirect::back());
    }

    let proxy_id = service_domain.proxy_id;
    let public = service_domain.scope_kind() == Scope::Public;
    let removed = service_domain.clone();
    service_domain.delete().await?;
    authentik::forget_guards_later(&hub, vec![removed])?;

    match proxies::sync_affected(&hub, proxy_id).await? {
        Ok(synced) if !public && !synced.missed.is_empty() => {
            inertia::flash("error", format!("Domain removed.\n{}", synced.missed.join("\n")))?;
        }
        Ok(_) => inertia::flash("toast", "Domain removed.")?,
        Err(error) => inertia::flash("error", format!("Domain removed, but the proxy didn't update: {error}"))?,
    }

    Ok(Redirect::back())
}
