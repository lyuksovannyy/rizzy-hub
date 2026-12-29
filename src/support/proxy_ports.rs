//! Who has a port of a machine, and whether a service may publish it or lead a name there. The Compose
//! tab, the domain form and every deploy ask here.

use std::collections::{BTreeMap, BTreeSet, btree_map};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::ops::RangeInclusive;

use hub_ops::compose_ports::{PortPlace, Written, places};
use hub_ops::proxy::{Bind, Protocol};
use hub_ops::rollout::Placement;
use hub_ops::{Runtime, Stack, wireguard};
use laravel::crypt::Encrypted;
use laravel::db;
use serde::Serialize;

use crate::models::{Database, Deployment, Project, Proxy, Server, Service, ServiceDomain, parse_env};
use crate::support::databases::{self, Links};
use crate::support::deploys::{self, Rest};
use crate::support::{catalog, proxies};

const WEB: [u16; 2] = [80, 443];
const DNS: u16 = 53;

/// Where the hub listens as it is installed.
const HUB: (Ipv4Addr, u16) = (Ipv4Addr::LOCALHOST, 8000);

/// The first port an engine without root may open, unless somebody changed that.
const UNPRIVILEGED: u16 = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// A deploy is refused, and a domain can't be saved.
    Error,
    Warning,
}

/// What there is to say against one port, in the words the owner reads everywhere.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub severity: Severity,
    /// The Compose service that publishes it. None for a domain.
    pub service: Option<String>,
    /// The other Compose service, where two publish the same port: its reader needs to know as well.
    pub other: Option<String>,
    /// The line in the whole file, from 1, and in the service's own piece of it. None where the port
    /// doesn't stand on a line the hub can name.
    pub line: Option<usize>,
    pub block_line: Option<usize>,
    pub port: u16,
    pub message: String,
}

impl Finding {
    /// About a port no Compose file publishes.
    pub fn alone(severity: Severity, port: u16, message: impl Into<String>) -> Self {
        Self {
            severity,
            service: None,
            other: None,
            line: None,
            block_line: None,
            port,
            message: message.into(),
        }
    }

    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }
}

/// Everything against the ports of `stack`, the Compose file `text` of `service`, in the order of the file.
pub async fn findings(service: &Service, stack: &Stack, text: &str) -> laravel::Result<Vec<Finding>> {
    if stack.services.iter().all(|part| part.ports.is_empty()) {
        return Ok(Vec::new());
    }

    Ok(Machine::seen_by(service).await?.judge(stack, &places(text)))
}

/// The errors among them: why `stack`, read from `service.compose`, can't be deployed to the service's
/// machine.
pub async fn refusals(service: &Service, stack: &Stack) -> laravel::Result<Vec<String>> {
    Ok(findings(service, stack, &service.compose)
        .await?
        .into_iter()
        .filter(Finding::is_error)
        .map(|finding| finding.message)
        .collect())
}

/// What is against a name of `service` that leads to `port`. `edited` is the domain as it is now.
pub async fn finding_for_name(
    service: &Service,
    port: u16,
    protocol: Protocol,
    edited: Option<&ServiceDomain>,
) -> laravel::Result<Option<Finding>> {
    let found = Machine::seen_by(service).await?.judge_name(port, protocol);
    // Where it leads already is no reason to refuse a sign-in in front of it.
    let stays = edited.is_some_and(|domain| domain.port == i64::from(port));

    Ok(found.map(|finding| match stays {
        true => Finding {
            severity: Severity::Warning,
            ..finding
        },
        false => finding,
    }))
}

/// Who is about to listen on a machine without being a service of it.
#[derive(Clone, Copy)]
pub enum Listener<'a> {
    /// The proxy, for a raw name of this service. `None` for an outside route.
    Proxy(Option<&'a Service>),
    /// A Garage the hub is about to install.
    Garage,
}

/// What is against `listener` opening a port at `binds` of `server`.
pub async fn finding_for_listener(
    server: &Server,
    listener: Listener<'_>,
    protocol: Protocol,
    port: u16,
    binds: &[Bind],
) -> laravel::Result<Option<Finding>> {
    if binds.is_empty() {
        return Ok(None);
    }

    Ok(Machine::seen_by_listener(server, listener)
        .await?
        .judge_listener(protocol, port, binds))
}

/// The ports of a machine that nobody has or wants: neither its services, databases and names nor what
/// the hub runs there, nor any saved file. For choosing one.
pub struct Free {
    machine: String,
    taken: BTreeSet<u16>,
    /// The first one its engine is known to open.
    lowest: u16,
}

impl Free {
    pub async fn on(server_id: Option<u64>) -> laravel::Result<Self> {
        let site = Box::pin(Site::read(Server::machine(server_id).await?, server_id, None)).await?;
        let itself = site.itself.iter().chain(&site.hub).map(|held| held.claim);
        let holders = site
            .tenants
            .iter()
            .flat_map(|tenant| &tenant.claims)
            .chain(site.databases.iter().map(|(_, claim)| claim))
            .chain(site.names.iter().map(|name| &name.claim))
            .chain(&site.garages)
            .chain(&site.wishes)
            .copied();

        Ok(Self {
            machine: site.machine_name(),
            taken: itself.chain(holders).flat_map(Claim::ports).collect(),
            lowest: site.limit().refused,
        })
    }

    /// The first one from `wanted` on, which is taken from here on. `Err` says that there is none.
    pub fn take(&mut self, wanted: u16) -> Result<u16, String> {
        let from = wanted.max(self.lowest);
        let port = (from..=u16::MAX)
            .find(|port| !self.taken.contains(port))
            .ok_or_else(|| {
                format!(
                    "No port from {from} up is free on {}. Change one of a service there first.",
                    self.machine
                )
            })?;
        self.taken.insert(port);

        Ok(port)
    }
}

/// Neighbouring ports of a machine that somebody holds on one of its addresses.
pub struct Taken {
    /// The service or the database.
    pub by: String,
    /// By the oldest name on a port nobody publishes, and not by the service itself.
    name: Option<Name>,
    claim: Claim,
}

impl Taken {
    pub fn holds(&self, protocol: Protocol, port: u16) -> bool {
        self.claim.protocol == wire(protocol) && self.claim.ports().contains(&port)
    }

    /// Whether only a name of this service holds it, which is never in the way of its other names.
    pub fn is_by_name_of(&self, service_id: Option<u64>) -> bool {
        self.name
            .as_ref()
            .is_some_and(|name| Some(name.service_id) == service_id)
    }

    /// "Blog publishes TCP port 8080", for a port it holds.
    pub fn told(&self, protocol: Protocol, port: u16) -> String {
        let port = format!("{} port {port}", protocol.slug().to_uppercase());

        match &self.name {
            Some(name) => format!("{} of {} leads to {port}", name.hostname, self.by),
            None => format!("{} publishes {port}", self.by),
        }
    }
}

/// What the machine's services, databases and names hold on one of its addresses, whether they run right
/// now or not. A port that a stopped service has let go is not among them.
pub async fn taken_at(server: &Server, address: Ipv4Addr) -> laravel::Result<Vec<Taken>> {
    let there = At::One(address.into());
    let wireguard = server.wireguard_ip();
    let services = services_on(server.placement()).await?;
    let (tenants, _) = tenants(&services, wireguard).await?;
    let of_services = tenants
        .into_iter()
        .flat_map(|tenant| tenant.claims.into_iter().map(move |claim| (tenant.name.clone(), claim)));
    let place = wireguard.map_or(At::Everywhere, |address| At::One(address.into()));
    let published: Vec<(String, Claim)> = of_services
        .chain(standalone_databases(server.placement(), place).await?)
        .collect();
    let names = match wireguard {
        Some(address) => names_of(&services, address).await?,
        None => Vec::new(),
    };
    let claims: Vec<Claim> = published.iter().map(|(_, claim)| *claim).collect();
    let by_name = first_names(&names, &claims).into_iter().map(|name| Taken {
        by: name.service.clone(),
        name: Some(name.clone()),
        claim: name.claim,
    });
    let by_name: Vec<Taken> = by_name.collect();

    Ok(published
        .into_iter()
        .map(|(by, claim)| Taken { by, name: None, claim })
        .chain(by_name)
        .filter(|taken| taken.claim.at.meets(there))
        .collect())
}

/// What is against a proxy that is about to come to `server`: it opens the web ports on every address.
pub async fn finding_for_new_proxy(server: &Server) -> laravel::Result<Option<Finding>> {
    against_all(server, &[Protocol::Tcp], &WEB, &[Bind::Everywhere]).await
}

/// What is against the DNS server of `server` answering on these addresses, before it does.
pub async fn finding_for_dns(
    server: &Server,
    addresses: impl IntoIterator<Item = Ipv4Addr>,
) -> laravel::Result<Option<Finding>> {
    let binds: Vec<Bind> = addresses.into_iter().map(Bind::Address).collect();

    against_all(server, &[Protocol::Tcp, Protocol::Udp], &[DNS], &binds).await
}

/// The first error against the proxy opening all of these.
async fn against_all(
    server: &Server,
    protocols: &[Protocol],
    ports: &[u16],
    binds: &[Bind],
) -> laravel::Result<Option<Finding>> {
    let machine = Machine::seen_by_listener(server, Listener::Proxy(None)).await?;

    Ok(protocols
        .iter()
        .flat_map(|protocol| ports.iter().map(move |port| (*protocol, *port)))
        .filter_map(|(protocol, port)| machine.judge_listener(protocol, port, binds))
        .find(Finding::is_error))
}

/// HTTPS is TCP to whoever has the port.
fn wire(protocol: Protocol) -> Protocol {
    match protocol {
        Protocol::Http => Protocol::Tcp,
        raw => raw,
    }
}

fn shown(protocol: Protocol, port: u16) -> String {
    match protocol {
        Protocol::Udp => format!("{port}/udp"),
        _ => port.to_string(),
    }
}

/// Where something listens on a machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum At {
    Everywhere,
    /// One address, or every one of its family: Podman and Docker open `0.0.0.0` for IPv4 alone and
    /// `[::]` for IPv6 alone.
    One(IpAddr),
}

impl At {
    fn meets(self, other: Self) -> bool {
        match (self, other) {
            (Self::One(one), Self::One(other)) => {
                let is_every = one.is_unspecified() || other.is_unspecified();
                one == other || (is_every && one.is_ipv4() == other.is_ipv4())
            }
            _ => true,
        }
    }

    /// Whether whoever listens here has all of `other` as well.
    fn covers(self, other: Self) -> bool {
        match (self, other) {
            (Self::Everywhere, _) => true,
            (Self::One(one), _) if one.is_unspecified() => other != Self::Everywhere && self.meets(other),
            _ => self == other,
        }
    }
}

impl From<IpAddr> for At {
    fn from(address: IpAddr) -> Self {
        Self::One(address)
    }
}

impl From<Bind> for At {
    fn from(bind: Bind) -> Self {
        match bind {
            Bind::Everywhere => Self::Everywhere,
            Bind::Address(address) => Self::One(address.into()),
        }
    }
}

/// Neighbouring ports at one place of a machine. The protocol is never `Http`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Claim {
    protocol: Protocol,
    at: At,
    first: u16,
    last: u16,
}

impl Claim {
    fn one(protocol: Protocol, at: At, port: u16) -> Self {
        Self {
            protocol: wire(protocol),
            at,
            first: port,
            last: port,
        }
    }

    fn ports(self) -> RangeInclusive<u16> {
        self.first..=self.last
    }

    /// The part of it that `other` is in the way of: the ports both have, where both have them.
    fn shared_with(self, other: &Self) -> Option<Self> {
        let (first, last) = (self.first.max(other.first), self.last.min(other.last));
        let meets = self.protocol == other.protocol && self.at.meets(other.at) && first <= last;

        meets.then_some(Self {
            at: if self.at.covers(other.at) { other.at } else { self.at },
            first,
            last,
            ..self
        })
    }

    fn meets(self, other: &Self) -> bool {
        self.shared_with(other).is_some()
    }

    fn without(self, other: &Self) -> Vec<Self> {
        let Some(shared) = self.shared_with(other) else {
            return vec![self];
        };
        let below = (self.first < shared.first).then(|| Self {
            last: shared.first - 1,
            ..self
        });
        let above = (shared.last < self.last).then(|| Self {
            first: shared.last + 1,
            ..self
        });

        below.into_iter().chain(above).collect()
    }
}

/// What `claims` leave of `of`. One that has a port on some of its addresses alone leaves it all of them.
fn left_of(of: Vec<Claim>, claims: &[Claim]) -> Vec<Claim> {
    claims.iter().fold(of, |left, claim| {
        left.into_iter()
            .flat_map(|part| match claim.at.covers(part.at) {
                true => part.without(claim),
                false => vec![part],
            })
            .collect()
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Holder {
    Proxy,
    Dns,
    ProxyFor(String),
    WireGuard,
    Garage,
    Hub,
    Service {
        name: String,
        rest: Rest,
        /// Its own names, each with where it leads. The hub's own one follows by itself.
        names: Vec<(String, Claim)>,
    },
    Database(String),
    Name {
        hostname: String,
        service: String,
    },
}

#[derive(Debug, Clone)]
struct Held {
    claim: Claim,
    by: Holder,
    /// Not for what the hub only takes to be so.
    sure: bool,
    /// What of it the asking service has, because it comes before this holder.
    yields: Vec<Claim>,
}

impl Held {
    fn sure(by: Holder, claim: Claim) -> Self {
        Self {
            claim,
            by,
            sure: true,
            yields: Vec::new(),
        }
    }

    /// Whether it is in the way of `one`, which is a single port.
    fn is_in_the_way_of(&self, one: &Claim) -> bool {
        self.claim.meets(one) && !self.yields.iter().any(|own| own.at.covers(one.at) && own.meets(one))
    }
}

/// A service of a machine that was deployed there.
struct Tenant {
    id: u64,
    name: String,
    rest: Rest,
    /// Its last good deploy there, by its id.
    since: u64,
    /// What it holds.
    claims: Vec<Claim>,
    /// What each part of that deploy published.
    ran: Vec<(String, Claim)>,
}

/// A name of a service, and where it leads on the service's machine.
#[derive(Clone)]
struct Name {
    service_id: u64,
    service: String,
    hostname: String,
    managed: bool,
    /// It is only about to come, with its service.
    arrives: bool,
    claim: Claim,
}

/// All that is known of the ports of a machine, before it is asked who is asking.
struct Site {
    server: Option<Server>,
    proxy: Option<Proxy>,
    /// What the hub runs there: the proxy, its DNS server and WireGuard.
    itself: Vec<Held>,
    hub: Vec<Held>,
    garages: Vec<Claim>,
    /// Whoever comes first has a port that two of them published.
    tenants: Vec<Tenant>,
    databases: Vec<(String, Claim)>,
    names: Vec<Name>,
    /// What the saved files publish.
    wishes: Vec<Claim>,
}

impl Site {
    /// `asker` is taken as it is given: a restore asks for it on another machine than its row says.
    async fn read(server: Option<Server>, placement: Option<u64>, asker: Option<&Service>) -> laravel::Result<Self> {
        let address = server.as_ref().and_then(Server::wireguard_ip);
        let place = address.map_or(At::Everywhere, |address| At::One(address.into()));
        let mut services = services_on(placement).await?;
        let (tenants, wishes) = tenants(&services, address).await?;
        let databases = standalone_databases(placement, place).await?;
        // One that only wants to come here has its names here then, but what it published here before it
        // left is somebody else's by now.
        let arriving = asker.filter(|asker| services.iter().all(|service| service.id != asker.id));
        services.extend(arriving.cloned());
        let mut names = match address {
            Some(address) => names_of(&services, address).await?,
            None => Vec::new(),
        };
        // However old they are: a port has its holder here already.
        for name in &mut names {
            name.arrives = arriving.is_some_and(|service| service.id == name.service_id);
        }
        names.sort_by_key(|name| name.arrives);

        let mut proxy = None;
        let (mut itself, mut garages) = (Vec::new(), Vec::new());
        if let Some(server) = &server {
            proxy = Proxy::query().filter(Proxy::server_id.eq(server.id)).first().await?;
            if let Some(proxy) = &proxy {
                let published = tenants.iter().flat_map(|tenant| &tenant.claims);
                let published: Vec<Claim> = published
                    .chain(databases.iter().map(|(_, claim)| claim))
                    .copied()
                    .collect();
                let first_names = first_names(&names, &published);
                itself = held_by_proxy(proxy, server, &published, &first_names).await?;
            }
            if server.wg_gateway {
                let claim = Claim::one(Protocol::Udp, At::Everywhere, wireguard::LISTEN_PORT);
                itself.push(Held::sure(Holder::WireGuard, claim));
            }
            for (garage, on) in catalog::garages().await? {
                let endpoint = url::Url::parse(&garage.endpoint).ok();
                let port = endpoint.and_then(|url| url.port_or_known_default());
                garages.extend(
                    port.filter(|_| on.id == server.id)
                        .map(|port| Claim::one(Protocol::Tcp, place, port)),
                );
            }
        }

        Ok(Self {
            itself,
            hub: match placement {
                Some(_) => Vec::new(),
                None => {
                    let report = server.as_ref().and_then(Server::preflight_report);
                    hub_itself(&report.map(|report| report.hub_listens).unwrap_or_default())
                }
            },
            garages,
            tenants,
            databases,
            names,
            wishes,
            proxy,
            server,
        })
    }

    /// What of each service's ports is its own, once whoever comes before it has taken theirs.
    fn settled(&self) -> Vec<(&Tenant, Vec<Claim>)> {
        let mut before: Vec<Claim> = self.databases.iter().map(|(_, claim)| *claim).collect();

        self.tenants
            .iter()
            .map(|tenant| {
                let own = left_of(tenant.claims.clone(), &before);
                before.extend(&tenant.claims);
                (tenant, own)
            })
            .collect()
    }

    fn machine_name(&self) -> String {
        let server = self.server.as_ref();

        server.map_or_else(|| "this machine".to_owned(), |server| server.name.clone())
    }

    fn runtime(&self) -> Runtime {
        self.server.as_ref().map(Server::runtime_kind).unwrap_or_default()
    }

    fn limit(&self) -> Limit {
        let opened = self.itself.iter().filter(|held| held.by != Holder::WireGuard);
        let lowest = opened.map(|held| held.claim.first).min().unwrap_or(WEB[0]);
        let report = self.server.as_ref().and_then(Server::preflight_report);

        Limit::of(
            self.runtime(),
            report.and_then(|report| report.port_start),
            self.proxy.as_ref().map(|proxy| proxy.status == "running"),
            lowest,
        )
    }

    /// What services and databases have there.
    fn published(&self) -> Vec<Claim> {
        let of_services = self.tenants.iter().flat_map(|tenant| &tenant.claims);

        of_services
            .chain(self.databases.iter().map(|(_, claim)| claim))
            .copied()
            .collect()
    }
}

/// The oldest name on each port that nobody publishes: it has the port.
fn first_names<'a>(names: &'a [Name], published: &[Claim]) -> Vec<&'a Name> {
    let mut first: Vec<&Name> = Vec::new();
    for name in names {
        let is_wish = !name.managed && !published.iter().any(|held| held.meets(&name.claim));
        if is_wish && !first.iter().any(|older| older.claim == name.claim) {
            first.push(name);
        }
    }

    first
}

/// `published` is what services and databases have there and `names` the names that have a port: the next
/// push leaves it to them.
async fn held_by_proxy(
    proxy: &Proxy,
    server: &Server,
    published: &[Claim],
    names: &[&Name],
) -> laravel::Result<Vec<Held>> {
    let mut held: Vec<Held> = WEB
        .map(|port| Held::sure(Holder::Proxy, Claim::one(Protocol::Tcp, At::Everywhere, port)))
        .into();
    let answers_on = [server.wireguard_ip(), proxies::lan_side(proxy)];
    for address in answers_on.into_iter().flatten().filter(|_| proxy.dns) {
        for protocol in [Protocol::Tcp, Protocol::Udp] {
            held.push(Held::sure(
                Holder::Dns,
                Claim::one(protocol, At::One(address.into()), DNS),
            ));
        }
    }
    for raw in proxies::raw_ports(proxy, server).await? {
        let claim = Claim::one(raw.protocol, raw.bind.into(), raw.port);
        let is_taken = published.iter().any(|held| held.meets(&claim))
            || names
                .iter()
                .any(|name| Some(name.service_id) != raw.service_id && name.claim.meets(&claim));
        if raw.gives_way && is_taken {
            continue;
        }
        held.push(Held::sure(Holder::ProxyFor(raw.hostname), claim));
    }

    Ok(held)
}

/// Where the hub listens on its own machine: as the last check read it, else as it is installed.
fn hub_itself(listens: &[String]) -> Vec<Held> {
    let known: Vec<Held> = listens
        .iter()
        .filter_map(|at| at.parse::<SocketAddr>().ok())
        .map(|at| {
            // `podman port` writes 0.0.0.0 for a port of both families too, and [::] for IPv6 alone.
            let place = match at.ip() {
                IpAddr::V4(Ipv4Addr::UNSPECIFIED) => At::Everywhere,
                address => At::One(address),
            };
            Held::sure(Holder::Hub, Claim::one(Protocol::Tcp, place, at.port()))
        })
        .collect();
    if !known.is_empty() {
        return known;
    }

    let (address, port) = HUB;
    vec![Held {
        claim: Claim::one(Protocol::Tcp, At::One(address.into()), port),
        by: Holder::Hub,
        sure: false,
        yields: Vec::new(),
    }]
}

async fn services_on(placement: Option<u64>) -> laravel::Result<Vec<Service>> {
    let there = match placement {
        Some(id) => Service::query().filter(Service::server_id.eq(id)),
        None => Service::query().filter(Service::server_id.is_null()),
    };

    there.get().await
}

/// What the owner calls each service: with its project where another one has the same name.
async fn called() -> laravel::Result<BTreeMap<u64, String>> {
    let services: Vec<(u64, String, u64)> = db::table("services").select(["id", "name", "project_id"]).get().await?;
    let projects = Project::query().get().await?;

    Ok(services
        .iter()
        .map(|(id, name, project_id)| {
            let is_shared = services.iter().any(|(other, same, _)| other != id && same == name);
            let project = projects.iter().find(|project| project.id == *project_id);
            let called = match project.filter(|_| is_shared) {
                Some(project) => format!("{name} in {}", project.name),
                None => name.clone(),
            };
            (*id, called)
        })
        .collect())
}

/// The services that were deployed where they are, the one that has a contested port first, and what
/// all the saved files publish. Every file is read as a deploy would read it: without the variables of
/// its project's databases it may not be readable, and its service would seem to hold nothing.
async fn tenants(services: &[Service], address: Option<Ipv4Addr>) -> laravel::Result<(Vec<Tenant>, Vec<Claim>)> {
    let called = called().await?;
    let mut links: BTreeMap<u64, Links> = BTreeMap::new();
    let (mut tenants, mut wishes) = (Vec::new(), Vec::new());
    for service in services {
        let links = match links.entry(service.project_id) {
            btree_map::Entry::Occupied(known) => known.into_mut(),
            btree_map::Entry::Vacant(unknown) => unknown.insert(databases::links(service).await?),
        };
        let saved = links.stack(service).ok().map(|stack| published_in(&stack, address));
        wishes.extend(saved.iter().flatten().map(|(_, claim)| *claim));

        let Some(last) = last_deployed(service).await? else {
            continue;
        };
        let file = match &last.compose {
            Some(compose) => Some((compose, &last.env)),
            // From before the hub kept it.
            None => last.presumed_compose.as_ref().map(|file| (file, &last.presumed_env)),
        };
        let read = match file {
            Some((compose, env)) => {
                let env = env.as_deref().map(String::as_str).unwrap_or_default();
                let stack = links.stack_from(service, compose, parse_env(env)).ok();
                stack.map(|stack| published_in(&stack, address))
            }
            None => saved.clone(),
        };
        // The file says something else once a database it reads from is gone.
        let made = made_with(&last, address);
        if read.is_none() && made.is_empty() {
            continue;
        }
        let mut ran = read.unwrap_or_default();
        ran.retain(|(part, _)| !made.contains_key(part));
        ran.extend(
            made.into_iter()
                .flat_map(|(part, claims)| claims.into_iter().map(move |claim| (part.clone(), claim))),
        );
        let rest = deploys::rest_of(service).await?;
        let held = ran.iter().map(|(_, claim)| *claim);
        let claims = match saved.filter(|_| rest == Rest::Stopped) {
            Some(saved) => held
                .flat_map(|claim| {
                    let kept = saved.iter().filter_map(move |(_, still)| claim.shared_with(still));
                    kept.collect::<Vec<_>>()
                })
                .collect(),
            None => held.collect(),
        };
        tenants.push(Tenant {
            id: service.id,
            name: called.get(&service.id).unwrap_or(&service.name).clone(),
            rest,
            since: last.id,
            claims,
            ran,
        });
    }
    tenants.sort_by_key(|tenant| std::cmp::Reverse((tenant.rest, tenant.since)));

    Ok((tenants, wishes))
}

/// What the containers of a deploy were made to publish, by their part of the file. Empty for a deploy
/// from before the hub wrote that down.
fn made_with(last: &LastDeploy, address: Option<Ipv4Addr>) -> BTreeMap<String, Vec<Claim>> {
    let placement: Placement = last
        .containers
        .as_deref()
        .and_then(|containers| serde_json::from_str(containers).ok())
        .unwrap_or_default();

    placement
        .into_iter()
        .filter_map(|(part, placed)| {
            let ports = placed.settings.get("ports")?.as_array()?;
            let claims = ports
                .iter()
                .filter_map(|port| Mapping::parse(port.as_str()?)?.claim(address));
            Some((part, claims.collect()))
        })
        .collect()
}

/// What each part of a stack publishes. Where nothing is said about the address it is `address`.
fn published_in(stack: &Stack, address: Option<Ipv4Addr>) -> Vec<(String, Claim)> {
    stack
        .services
        .iter()
        .flat_map(|part| part.ports.iter().map(move |port| (part, port)))
        .filter_map(|(part, port)| Some((part.name.clone(), Mapping::parse(port)?.claim(address)?)))
        .collect()
}

/// A deployment without its log, which is long.
#[derive(db::FromRow)]
struct LastDeploy {
    id: u64,
    compose: Option<String>,
    env: Option<Encrypted<String>>,
    presumed_compose: Option<String>,
    presumed_env: Option<Encrypted<String>>,
    containers: Option<Encrypted<String>>,
    server_id: Option<u64>,
}

/// The deploy that worked last, if that was on the machine the service is on. One from before it was
/// moved away and back says nothing: others may have its ports since.
async fn last_deployed(service: &Service) -> laravel::Result<Option<LastDeploy>> {
    let last = db::table("deployments")
        .select([
            "id",
            "compose",
            "env",
            "presumed_compose",
            "presumed_env",
            "containers",
            "server_id",
        ])
        .filter(Deployment::service_id.eq(service.id))
        .filter(Deployment::action.eq("deploy"))
        .filter(Deployment::status.eq("succeeded"))
        .order_by(Deployment::id.desc())
        .first::<LastDeploy>()
        .await?;

    Ok(last.filter(|last| {
        // From before the hub wrote down either.
        let is_unknown = last.server_id.is_none() && last.compose.is_none();
        is_unknown || last.server_id == service.server_id
    }))
}

async fn standalone_databases(placement: Option<u64>, place: At) -> laravel::Result<Vec<(String, Claim)>> {
    let alone = Database::query().filter(Database::service_id.is_null());
    let there = match placement {
        Some(id) => alone.filter(Database::server_id.eq(id)),
        None => alone.filter(Database::server_id.is_null()),
    };

    Ok(there
        .get()
        .await?
        .into_iter()
        .filter_map(|database| {
            let port = u16::try_from(database.port).ok().filter(|port| *port > 0)?;
            Some((database.name, Claim::one(Protocol::Tcp, place, port)))
        })
        .collect())
}

/// Every name of these services, the oldest first.
async fn names_of(services: &[Service], address: Ipv4Addr) -> laravel::Result<Vec<Name>> {
    let called = called().await?;
    let ids: Vec<u64> = services.iter().map(|service| service.id).collect();
    if ids.is_empty() {
        return Ok(Vec::new());
    }

    Ok(ServiceDomain::query()
        .filter(ServiceDomain::service_id.is_in(ids))
        .order_by(ServiceDomain::id.asc())
        .get()
        .await?
        .into_iter()
        .filter_map(|domain| {
            let service_id = domain.service_id?;
            let protocol = Protocol::parse(&domain.protocol)?;
            let port = u16::try_from(domain.port).ok()?;
            Some(Name {
                service_id,
                service: called.get(&service_id).cloned().unwrap_or_default(),
                hostname: domain.hostname,
                managed: domain.managed,
                arrives: false,
                claim: Claim::one(protocol, At::One(address.into()), port),
            })
        })
        .collect())
}

/// Which ports need root on a machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Limit {
    /// The engine opens none below it.
    refused: u16,
    /// It may not open those below it.
    doubted: u16,
    /// Whether "Check server" would settle the doubt.
    check_tells: bool,
}

impl Limit {
    const NONE: Self = Self {
        refused: 0,
        doubted: 0,
        check_tells: false,
    };

    /// `read` is what the last check found, `pushed` whether the proxy's last push succeeded, if there
    /// is a proxy, and `lowest` its lowest port, down to which `rizzy-wg ports` lets the engine go.
    fn of(runtime: Runtime, read: Option<u16>, pushed: Option<bool>, lowest: u16) -> Self {
        let (refused, doubted, check_tells) = match (runtime, pushed) {
            // Its `rootlesskit` may have been allowed more, which no number shows.
            (Runtime::Docker, _) => (0, read.unwrap_or(0), false),
            (Runtime::Podman, Some(true)) => (read.unwrap_or(lowest).min(lowest), lowest, true),
            (Runtime::Podman, Some(false)) => (0, read.unwrap_or(UNPRIVILEGED), false),
            (Runtime::Podman, None) => (read.unwrap_or(0), read.unwrap_or(UNPRIVILEGED), true),
        };

        Self {
            refused,
            doubted,
            check_tells,
        }
    }
}

/// The ports of one machine as whoever asks finds them.
struct Machine {
    /// "home", or "this machine" while the hub's own isn't among the servers.
    name: String,
    is_server: bool,
    runtime: Runtime,
    wireguard: Option<Ipv4Addr>,
    /// In the order in which they are named: the first one is said.
    held: Vec<Held>,
    limit: Limit,
    /// The asking service, and what its own last good deploy published there.
    asker: String,
    proven: Vec<(String, Claim)>,
    rest: Option<Rest>,
    /// Names of others, which open the asking service where it publishes the port they lead to.
    led: Vec<Name>,
    /// Where all names of others lead.
    names: Vec<Claim>,
}

impl Machine {
    async fn seen_by(service: &Service) -> laravel::Result<Self> {
        let server = Server::machine(service.server_id).await?;
        let site = Box::pin(Site::read(server, service.server_id, Some(service))).await?;

        Ok(Self::of(site, Some(service), false))
    }

    async fn seen_by_listener(server: &Server, listener: Listener<'_>) -> laravel::Result<Self> {
        let mut site = Box::pin(Site::read(Some(server.clone()), server.placement(), None)).await?;
        let Listener::Proxy(service) = listener else {
            return Ok(Self::of(site, None, false));
        };
        // Its own routes and what it may not open are the proxy's to say.
        site.itself.clear();

        Ok(Self {
            limit: Limit::NONE,
            ..Self::of(site, service, true)
        })
    }

    /// With `is_listening`, what the asker publishes is as much in the way as a neighbour's, and only
    /// its names aren't.
    fn of(site: Site, asker: Option<&Service>, is_listening: bool) -> Self {
        let id = asker.map(|service| service.id);
        let is_asker = |tenant: &Tenant| Some(tenant.id) == id && !is_listening;
        let settled = site.settled();
        let place = settled.iter().position(|(tenant, _)| is_asker(tenant));
        let own = place.map(|place| &settled[place]);

        let garages = site.garages.iter().filter(|claim| {
            let services = site.tenants.iter().flat_map(|tenant| &tenant.claims);
            !services.into_iter().any(|held| held.meets(claim))
        });
        let services = settled
            .iter()
            .enumerate()
            .filter(|(at, _)| Some(*at) != place)
            .flat_map(|(at, (tenant, claims))| {
                let names = site
                    .names
                    .iter()
                    .filter(|name| name.service_id == tenant.id && !name.managed);
                let by = Holder::Service {
                    name: tenant.name.clone(),
                    rest: tenant.rest,
                    names: names.map(|name| (name.hostname.clone(), name.claim)).collect(),
                };
                let yields = own.filter(|_| place < Some(at)).map(|(_, own)| own.clone());
                claims.iter().map(move |claim| Held {
                    yields: yields.clone().unwrap_or_default(),
                    ..Held::sure(by.clone(), *claim)
                })
            });
        let databases = site
            .databases
            .iter()
            .map(|(name, claim)| Held::sure(Holder::Database(name.clone()), *claim));
        let first_names = first_names(&site.names, &site.published());
        let names = first_names
            .iter()
            .filter(|name| Some(name.service_id) != id)
            .map(|name| {
                let by = Holder::Name {
                    hostname: name.hostname.clone(),
                    service: name.service.clone(),
                };
                Held::sure(by, name.claim)
            });
        let held = site
            .itself
            .iter()
            .cloned()
            .chain(garages.map(|claim| Held::sure(Holder::Garage, *claim)))
            .chain(site.hub.iter().cloned())
            .chain(services)
            .chain(databases)
            .chain(names)
            .collect();

        let of_others = || site.names.iter().filter(|name| Some(name.service_id) != id);
        // A database that has the port as well is what they open.
        let led = of_others().filter(|name| !site.databases.iter().any(|(_, claim)| claim.meets(&name.claim)));

        Self {
            name: site.machine_name(),
            is_server: site.server.is_some(),
            runtime: site.runtime(),
            wireguard: site.server.as_ref().and_then(Server::wireguard_ip),
            held,
            limit: site.limit(),
            asker: asker.map(|service| service.name.clone()).unwrap_or_default(),
            proven: own.map(|(tenant, _)| tenant.ran.clone()).unwrap_or_default(),
            rest: own.map(|(tenant, _)| tenant.rest),
            led: led.cloned().collect(),
            names: of_others().map(|name| name.claim).collect(),
        }
    }

    /// With the lines, and the advice each entry can take, from `compose_ports::places`.
    fn judge(&self, stack: &Stack, places: &BTreeMap<String, Vec<PortPlace>>) -> Vec<Finding> {
        let entries = self.entries(stack, places);
        let mut advised = Vec::new();
        let mut findings = Vec::new();

        for (index, entry) in entries.iter().enumerate() {
            let finding = |severity, said: Said| Finding {
                severity,
                service: Some(entry.service.to_owned()),
                other: said.other,
                line: entry.place.map(|place| place.line),
                block_line: entry.place.map(|place| place.block_line),
                port: said.port,
                message: said.message,
            };
            let said = |severity| self.against_entry(entry, &entries[..index], severity);

            let errors = said(Severity::Error);
            if !errors.is_empty() {
                findings.extend(errors.into_iter().map(|mut error| {
                    if let Some(advice) = self.advice(entry, error.port, &entries, &mut advised) {
                        error.message = format!("{} {advice}", error.message);
                    }
                    finding(Severity::Error, error)
                }));
                continue;
            }
            let doubt = said(Severity::Warning).into_iter().next();
            let warnings = doubt.into_iter().chain(self.names_led_to(entry));
            findings.extend(warnings.map(|warning| finding(Severity::Warning, warning)));
        }

        findings
    }

    /// Nothing on a machine without a WireGuard address: no name leads there.
    fn judge_name(&self, port: u16, protocol: Protocol) -> Option<Finding> {
        let address = At::One(self.wireguard?.into());

        self.judge_claims(&[Claim::one(protocol, address, port)])
    }

    fn judge_listener(&self, protocol: Protocol, port: u16, binds: &[Bind]) -> Option<Finding> {
        let claims: Vec<Claim> = binds
            .iter()
            .map(|bind| Claim::one(protocol, (*bind).into(), port))
            .collect();

        self.judge_claims(&claims)
    }

    fn judge_claims(&self, claims: &[Claim]) -> Option<Finding> {
        [Severity::Error, Severity::Warning].into_iter().find_map(|severity| {
            claims.iter().find_map(|claim| {
                let said = self.taken_from(claim, severity).into_iter().next();
                let said = said.or_else(|| self.needs_root(claim, severity))?;
                Some(Finding::alone(severity, said.port, said.message))
            })
        })
    }

    /// The published ports in the order a person reads them, not in the one the services start in.
    fn entries<'a>(&self, stack: &'a Stack, places: &'a BTreeMap<String, Vec<PortPlace>>) -> Vec<Entry<'a>> {
        let mut services: Vec<_> = stack
            .services
            .iter()
            .map(|service| (service, places.get(&service.name).map_or(&[][..], Vec::as_slice)))
            .collect();
        services.sort_by_key(|(_, places)| places.first().map_or(usize::MAX, |place| place.line));

        services
            .into_iter()
            .flat_map(|(service, places)| {
                service.ports.iter().enumerate().filter_map(|(index, text)| {
                    let mapping = Mapping::parse(text)?;
                    Some(Entry {
                        service: &service.name,
                        text,
                        claim: mapping.claim(self.wireguard)?,
                        mapping,
                        place: places.get(index),
                    })
                })
            })
            .collect()
    }

    /// Everything of this severity against an entry, by what is said first. `before` are the entries
    /// above it.
    fn against_entry(&self, entry: &Entry<'_>, before: &[Entry<'_>], severity: Severity) -> Vec<Said> {
        let taken = self.taken_from(&entry.claim, severity);
        if !taken.is_empty() {
            return taken;
        }
        let twice = self.published_twice(entry, before, severity);
        if !twice.is_empty() {
            return twice;
        }

        self.needs_root(&entry.claim, severity).into_iter().collect()
    }

    /// Each holder of one of these ports once, with the first port it has.
    fn taken_from(&self, claim: &Claim, severity: Severity) -> Vec<Said> {
        let mut named: Vec<&Holder> = Vec::new();
        let mut taken = Vec::new();
        let in_the_way: Vec<&Held> = self.held.iter().filter(|held| held.claim.meets(claim)).collect();
        if in_the_way.is_empty() {
            return taken;
        }

        for port in claim.ports() {
            let one = Claim::one(claim.protocol, claim.at, port);
            let first = in_the_way
                .iter()
                .find(|held| held.is_in_the_way_of(&one) && self.severity_of(held, &one) == severity);
            if let Some(held) = first.filter(|held| !named.contains(&&held.by)) {
                named.push(&held.by);
                taken.push(Said::new(port, self.sentence(held, &one)));
            }
        }

        taken
    }

    fn severity_of(&self, held: &Held, wanted: &Claim) -> Severity {
        let worked = match held.by {
            Holder::Hub => self.is_proven(wanted),
            // That database may never have started.
            Holder::Database(_) => self.is_proven(wanted) && self.rest != Some(Rest::Stopped),
            _ => false,
        };

        match worked || !held.sure {
            true => Severity::Warning,
            false => Severity::Error,
        }
    }

    /// Whether the asking service's last good deploy published this port on the same address, or on every
    /// one. A single address proves nothing about all of them.
    fn is_proven(&self, wanted: &Claim) -> bool {
        self.proven
            .iter()
            .any(|(_, ran)| ran.at.covers(wanted.at) && ran.meets(wanted))
    }

    fn sentence(&self, held: &Held, wanted: &Claim) -> String {
        let port = format!("Port {} on {}", shown(wanted.protocol, wanted.first), self.name);

        match &held.by {
            Holder::Proxy => format!("{port} belongs to the proxy."),
            Holder::Dns => format!("{port} belongs to the DNS server."),
            Holder::ProxyFor(hostname) => format!("{port} belongs to the proxy, for {hostname}."),
            Holder::WireGuard => format!("{port} belongs to WireGuard."),
            Holder::Garage => format!("{port} belongs to Garage."),
            Holder::Hub if held.sure => format!("{port} belongs to Rizzy Hub."),
            Holder::Hub => format!("{port} probably belongs to Rizzy Hub."),
            Holder::Service { name, rest, names } => {
                let there = format!("there{}", self.names_in_the_way(names, held, wanted));
                let way_out = match rest {
                    Rest::Runs => String::new(),
                    Rest::Failed => format!(
                        " {name} has failed: change it {there} and deploy, or stop {name}, then saving the change is enough."
                    ),
                    Rest::Stopped => {
                        format!(" {name} is stopped and keeps the port until you change it {there} or delete {name}.")
                    }
                };
                format!("{port} belongs to {name}.{way_out}")
            }
            Holder::Database(name) => format!("{port} belongs to the database {name}."),
            Holder::Name { hostname, service } => {
                format!("{port} belongs to {service}: its name {hostname} leads there.")
            }
        }
    }

    /// The names of a holder that keep the port for it once its file has let go of it.
    fn names_in_the_way(&self, names: &[(String, Claim)], held: &Held, wanted: &Claim) -> String {
        let mut hostnames: Vec<&str> = names
            .iter()
            .filter(|(_, leads_to)| leads_to.first == wanted.first && leads_to.meets(&held.claim))
            .map(|(hostname, _)| hostname.as_str())
            .collect();
        hostnames.sort_unstable();
        hostnames.dedup();

        match hostnames[..] {
            [] => String::new(),
            [one] => format!(" and in its name {one}"),
            [one, other] => format!(" and in its names {one} and {other}"),
            _ => format!(" and in its {} names", hostnames.len()),
        }
    }

    /// Each Compose service above that publishes a port of this entry too.
    fn published_twice(&self, entry: &Entry<'_>, before: &[Entry<'_>], severity: Severity) -> Vec<Said> {
        let mut twice: Vec<Said> = Vec::new();
        for above in before {
            let Some(shared) = entry.claim.shared_with(&above.claim) else {
                continue;
            };
            let is_same = above.service == entry.service;
            let other = (!is_same).then_some(above.service);
            if twice.iter().any(|said| said.other.as_deref() == other) {
                continue;
            }
            let clash = shared
                .ports()
                .filter(|port| !is_same || !self.is_one_port(&above.mapping, &entry.mapping, *port))
                .find(|port| {
                    let worked = !is_same && self.is_proven_twice(entry, above, before, *port);
                    worked == (severity == Severity::Warning)
                });
            let Some(port) = clash else {
                continue;
            };
            let shown = shown(shared.protocol, port);
            twice.push(Said {
                port,
                message: match other {
                    None => format!("Port {shown} is published twice by {}.", entry.service),
                    Some(other) => format!("Port {shown} is published twice, by {other} and by {}.", entry.service),
                },
                other: other.map(str::to_owned),
            });
        }

        twice
    }

    /// Whether two entries of one service publish a port as one, on the very same address: Podman takes
    /// that for a repetition and Docker refuses it.
    fn is_one_port(&self, one: &Mapping<'_>, other: &Mapping<'_>, port: u16) -> bool {
        self.runtime == Runtime::Podman
            && one.host_ip(self.wireguard) == other.host_ip(self.wireguard)
            && one.behind(port).is_some()
            && one.behind(port) == other.behind(port)
    }

    /// Whether the last good deploy had this port in as many of its services as well: a job that has
    /// ended gives it to the next one. Published once it proves nothing about two, nor twice about three.
    fn is_proven_twice(&self, one: &Entry<'_>, other: &Entry<'_>, before: &[Entry<'_>], port: u16) -> bool {
        let wanted = |entry: &Entry<'_>| Claim::one(entry.claim.protocol, entry.claim.at, port);
        let publishers = |entry: &Entry<'_>| -> BTreeSet<&str> {
            let wanted = wanted(entry);
            let ran = self.proven.iter();
            ran.filter(|(_, ran)| ran.at == wanted.at && ran.meets(&wanted))
                .map(|(service, _)| service.as_str())
                .collect()
        };
        let (ones, others) = (publishers(one), publishers(other));
        let all = before.iter().filter(|above| above.claim.meets(&wanted(one)));
        let (mut now, mut then) = (BTreeSet::from([one.service]), ones.clone());
        for above in all {
            now.insert(above.service);
            then.extend(publishers(above));
        }

        ones.iter().any(|one| others.iter().any(|other| one != other)) && then.len() >= now.len()
    }

    fn needs_root(&self, claim: &Claim, severity: Severity) -> Option<Said> {
        let Limit {
            refused,
            doubted,
            check_tells,
        } = self.limit;
        let engine = self.runtime.label();
        let port = |port| format!("Port {} on {}", shown(claim.protocol, port), self.name);

        if claim.first < refused {
            let unproven = claim
                .ports()
                .take_while(|port| *port < refused)
                .find(|port| !self.is_proven(&Claim::one(claim.protocol, claim.at, *port)));
            if unproven.is_some() != (severity == Severity::Error) {
                return None;
            }
            let first = unproven.unwrap_or(claim.first);
            return Some(Said::new(
                first,
                format!(
                    "{} needs root: {engine} there opens ports from {refused} up. \
                     If you changed that limit, check the server again.",
                    port(first)
                ),
            ));
        }
        if claim.first >= doubted || severity == Severity::Error {
            return None;
        }
        let way_out = match (check_tells, self.is_server) {
            (false, _) => "",
            (true, true) => " Check the server, then the hub knows.",
            (true, false) => " Add this machine under Servers, then the hub can check.",
        };

        Some(Said::new(
            claim.first,
            format!(
                "{} may need root: {engine} usually opens ports from {doubted} up only.{way_out}",
                port(claim.first)
            ),
        ))
    }

    /// Names of other services that lead to a port this one publishes: they open it, without whatever
    /// stands in front of its own names. Those of one service on one port are said together.
    fn names_led_to(&self, entry: &Entry<'_>) -> Vec<Said> {
        let mut led: Vec<(&Name, Vec<&str>)> = Vec::new();
        for name in self.led.iter().filter(|name| name.claim.meets(&entry.claim)) {
            let is_alike = |(first, _): &&mut (&Name, Vec<&str>)| {
                (first.service_id, first.managed, first.claim) == (name.service_id, name.managed, name.claim)
            };
            match led.iter_mut().find(is_alike) {
                Some((_, hostnames)) if hostnames.contains(&name.hostname.as_str()) => {}
                Some((_, hostnames)) => hostnames.push(&name.hostname),
                None => led.push((name, vec![&name.hostname])),
            }
        }

        led.into_iter()
            .map(|(name, hostnames)| {
                let (port, asker, service) = (name.claim.first, &self.asker, &name.service);
                let (names, lead, they_open) = match hostnames[..] {
                    [one] => (one.to_owned(), "leads", "the name opens"),
                    [one, other] => (format!("{one} and {other}"), "lead", "the names open"),
                    _ => (format!("{} names", hostnames.len()), "lead", "the names open"),
                };
                // The hub's own name follows what its service publishes, and only there.
                let way_out = match name.managed {
                    true => format!("Until {service} is deployed with another port, {they_open} {asker}."),
                    false => format!("Change that port, or {they_open} {asker}."),
                };
                Said::new(
                    port,
                    format!(
                        "{names} of {service} {lead} to port {} on {}, which {asker} publishes. {way_out}",
                        shown(name.claim.protocol, port),
                        self.name
                    ),
                )
            })
            .collect()
    }

    /// What to write in place of an entry whose `port` is refused.
    fn advice(&self, entry: &Entry<'_>, port: u16, entries: &[Entry<'_>], advised: &mut Vec<Claim>) -> Option<String> {
        let service = entry.service;
        let written = entry.place.map_or(Written::Unknown, |place| place.written);
        if entry.claim.first != entry.claim.last {
            return Some(match written {
                Written::Plain => format!("Leave it out of {} under ports of {service}.", entry.text),
                _ => format!("Leave port {port} out of that range."),
            });
        }
        let free = self.free_beside(&entry.claim, entries, advised)?;
        advised.push(Claim::one(entry.claim.protocol, entry.claim.at, free));
        let is_free = format!("Port {} is free", shown(entry.claim.protocol, free));

        // A line with a variable is never written out: that would take the variable out of the file.
        Some(match written {
            Written::Plain => format!("Write {} under ports of {service}.", entry.mapping.on(free)),
            Written::PortFromVariable => format!("{is_free}: change it in the environment."),
            Written::OtherFromVariable => {
                format!("{is_free}: write it in place of {port} under ports of {service}.")
            }
            Written::Unknown => format!("{is_free}."),
        })
    }

    /// The first port nobody has, wants or was told to take, near the one that is refused.
    fn free_beside(&self, refused: &Claim, entries: &[Entry<'_>], advised: &[Claim]) -> Option<u16> {
        let from = match refused.first {
            80 => 8080,
            443 => 8443,
            DNS => 5353,
            port if port < self.limit.doubted => port.checked_add(8000)?,
            port => port.checked_add(1)?,
        };
        let in_the_way: Vec<Claim> = self
            .held
            .iter()
            .map(|held| held.claim)
            .chain(entries.iter().map(|entry| entry.claim))
            .chain(advised.iter().copied())
            .chain(self.names.iter().copied())
            .collect();

        (from.max(self.limit.doubted)..=u16::MAX).find(|port| {
            let one = Claim::one(refused.protocol, refused.at, *port);
            !in_the_way.iter().any(|claim| claim.meets(&one))
        })
    }
}

/// One line under `ports:` of a Compose service.
struct Entry<'a> {
    service: &'a str,
    /// As the parser wrote it out.
    text: &'a str,
    mapping: Mapping<'a>,
    claim: Claim,
    place: Option<&'a PortPlace>,
}

struct Said {
    port: u16,
    other: Option<String>,
    message: String,
}

impl Said {
    fn new(port: u16, message: String) -> Self {
        Self {
            port,
            other: None,
            message,
        }
    }
}

/// `address:host:container/protocol`, with a host half.
struct Mapping<'a> {
    address: Option<&'a str>,
    first: u16,
    last: u16,
    container: &'a str,
    protocol: String,
}

impl<'a> Mapping<'a> {
    /// `None` where the engine picks the port, or refuses it before anything is stopped.
    fn parse(written: &'a str) -> Option<Self> {
        let (ports, protocol) = written.split_once('/').unwrap_or((written, "tcp"));
        let mut parts = ports.rsplitn(3, ':');
        let (container, host) = (parts.next()?, parts.next()?);
        let (first, last) = range(host)?;

        Some(Self {
            address: parts.next(),
            first,
            last,
            container,
            protocol: protocol.to_ascii_lowercase(),
        })
    }

    /// The address it names. Without one, services listen on the machine's WireGuard address.
    fn host_ip(&self, wireguard: Option<Ipv4Addr>) -> Option<IpAddr> {
        match self.address {
            None => wireguard.map(IpAddr::V4),
            Some(address) => address.trim_matches(['[', ']']).parse().ok(),
        }
    }

    /// `None` for what the hub doesn't judge, such as SCTP.
    fn claim(&self, wireguard: Option<Ipv4Addr>) -> Option<Claim> {
        let at = match (self.host_ip(wireguard), self.address) {
            (Some(address), _) => address.into(),
            (None, None) => At::Everywhere,
            (None, Some(_)) => return None,
        };
        let protocol = match self.protocol.as_str() {
            "tcp" => Protocol::Tcp,
            "udp" => Protocol::Udp,
            _ => return None,
        };

        Some(Claim {
            protocol,
            at,
            first: self.first,
            last: self.last,
        })
    }

    /// The port in the container behind `port` of the machine.
    fn behind(&self, port: u16) -> Option<u16> {
        let (first, last) = range(self.container)?;

        match first == last {
            true => Some(first),
            false => first.checked_add(port.checked_sub(self.first)?),
        }
    }

    /// The same mapping on another port of the machine.
    fn on(&self, port: u16) -> String {
        let address = self.address.map(|address| format!("{address}:")).unwrap_or_default();
        let protocol = match self.protocol.as_str() {
            "tcp" => String::new(),
            other => format!("/{other}"),
        };

        format!("{address}{port}:{}{protocol}", self.container)
    }
}

/// `8080` or `8080-8090`. Not 0, for which the engine picks one, and not backwards.
fn range(written: &str) -> Option<(u16, u16)> {
    let (first, last) = written.split_once('-').unwrap_or((written, written));
    let (first, last) = (first.parse().ok()?, last.parse().ok()?);

    (0 < first && first <= last).then_some((first, last))
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIREGUARD: Ipv4Addr = Ipv4Addr::new(10, 213, 7, 2);
    const LAN: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 5);
    const ON_WIREGUARD: At = At::One(IpAddr::V4(WIREGUARD));
    const ON_LAN: At = At::One(IpAddr::V4(LAN));

    /// A server nobody has a port of, and a service that never ran there.
    fn vps() -> Machine {
        Machine {
            name: "vps".into(),
            is_server: true,
            runtime: Runtime::Podman,
            wireguard: Some(WIREGUARD),
            held: Vec::new(),
            limit: Limit::NONE,
            asker: "Shop".into(),
            proven: Vec::new(),
            rest: None,
            led: Vec::new(),
            names: Vec::new(),
        }
    }

    fn tcp(at: At, port: u16) -> Claim {
        Claim::one(Protocol::Tcp, at, port)
    }

    fn with_proxy(more: Vec<Held>) -> Machine {
        let web = WEB.map(|port| Held::sure(Holder::Proxy, tcp(At::Everywhere, port)));

        Machine {
            held: web.into_iter().chain(more).collect(),
            ..vps()
        }
    }

    fn dns() -> Vec<Held> {
        [Protocol::Tcp, Protocol::Udp]
            .map(|protocol| Held::sure(Holder::Dns, Claim::one(protocol, ON_WIREGUARD, DNS)))
            .into()
    }

    fn blog(rest: Rest, claim: Claim) -> Held {
        let by = Holder::Service {
            name: "Blog".into(),
            rest,
            names: Vec::new(),
        };
        Held::sure(by, claim)
    }

    fn judged(machine: &Machine, yaml: &str) -> Vec<Finding> {
        let stack = Stack::parse("x", yaml, &BTreeMap::new()).unwrap();
        machine.judge(&stack, &places(yaml))
    }

    /// What is said of these ports of a service `web`.
    fn said(machine: &Machine, ports: &[&str]) -> Vec<String> {
        let messages = judged(machine, &web(ports)).into_iter().map(|finding| finding.message);
        messages.collect()
    }

    fn web(ports: &[&str]) -> String {
        let ports: String = ports.iter().map(|port| format!("      - '{port}'\n")).collect();
        format!("services:\n  web:\n    image: x\n    ports:\n{ports}")
    }

    fn severities(findings: &[Finding]) -> Vec<Severity> {
        findings.iter().map(|finding| finding.severity).collect()
    }

    #[test]
    fn a_raw_port_is_taken_where_the_proxy_listens_on_it() {
        let raw = |at| with_proxy(vec![Held::sure(Holder::ProxyFor("db.lan".into()), tcp(at, 5432))]);
        let refusal = "Port 5432 on vps belongs to the proxy, for db.lan. Write 5433:5432 under ports of web.";
        for at in [At::Everywhere, ON_WIREGUARD] {
            assert_eq!(said(&raw(at), &["5432:5432"]), [refusal]);
        }
        // Services listen on the WireGuard address unless they say otherwise.
        assert!(said(&raw(ON_LAN), &["5432:5432"]).is_empty());
        assert!(said(&raw(At::Everywhere), &["5432:5432/udp"]).is_empty());
        for clash in ["0.0.0.0:5432:5432", "192.168.1.5:5432:5432"] {
            assert_eq!(said(&raw(ON_LAN), &[clash]).len(), 1);
        }
    }

    #[test]
    fn a_port_of_the_proxy_is_refused_with_the_line_to_write() {
        let machine = with_proxy(dns());
        for (port, number, line) in [
            ("80", 80, "8080:80"),
            ("80:3000", 80, "8080:3000"),
            ("443:443", 443, "8443:443"),
            ("0.0.0.0:80:80/tcp", 80, "0.0.0.0:8080:80"),
            ("80:80/TCP", 80, "8080:80"),
            ("127.0.0.1:80:80", 80, "127.0.0.1:8080:80"),
            ("[fd00::5]:80:80", 80, "[fd00::5]:8080:80"),
        ] {
            assert_eq!(
                said(&machine, &[port]),
                [format!(
                    "Port {number} on vps belongs to the proxy. Write {line} under ports of web."
                )]
            );
        }
        assert_eq!(
            said(&machine, &["79-81:79-81"]),
            ["Port 80 on vps belongs to the proxy. Leave it out of 79-81:79-81 under ports of web."]
        );
        for free in ["8080:80", "443:443/udp", "127.0.0.1::80", "80:80/sctp"] {
            assert!(said(&machine, &[free]).is_empty(), "{free}");
        }
    }

    #[test]
    fn the_line_to_write_names_a_port_nobody_has() {
        let refused = |ports: &str, api: &str| {
            let yaml = format!(
                "services:\n  web:\n    image: x\n    ports: [{ports}]\n  api:\n    image: x\n    ports: [{api}]\n"
            );
            let raw = Held::sure(Holder::ProxyFor("db.lan".into()), tcp(At::Everywhere, 8443));
            let machine = with_proxy(dns().into_iter().chain([raw]).collect());
            let findings = judged(&machine, &yaml);
            let lines = findings.iter().map(|finding| {
                let (_, line) = finding.message.split_once("Write ").expect("a line to write");
                line.split_once(" under").expect("where to write it").0.to_owned()
            });
            lines.collect::<Vec<_>>()
        };

        assert_eq!(refused("8080, '80'", "80, 443"), ["8081:80", "8082:80", "8444:443"]);
        assert_eq!(refused("'8080-8089:1-10', 80", "'9000:9000'"), ["8090:80"]);
        // A port is free for UDP when only TCP has it.
        assert_eq!(refused("53, 53/udp", "'5353:1'"), ["5354:53", "5353:53/udp"]);
    }

    #[test]
    fn the_dns_port_is_only_taken_where_dns_is_on() {
        let machine = with_proxy(dns());
        for port in ["53/udp", "53:53/UDP"] {
            assert_eq!(
                said(&machine, &[port]),
                ["Port 53/udp on vps belongs to the DNS server. Write 5353:53/udp under ports of web."]
            );
        }
        assert!(said(&with_proxy(Vec::new()), &["53/udp"]).is_empty());
        // It listens on the addresses it has and no other.
        for free in ["127.0.0.1:53:53", "192.168.9.9:53:53", "[fd00::5]:53:53"] {
            assert!(said(&machine, &[free]).is_empty(), "{free}");
        }
        assert_eq!(said(&machine, &["0.0.0.0:53:53"]).len(), 1);
    }

    #[test]
    fn a_port_meets_another_only_on_the_same_address_and_protocol() {
        let claim = |port: &str| Mapping::parse(port).unwrap().claim(Some(WIREGUARD)).unwrap();
        for (one, other, meets) in [
            ("8080:80", "10.213.7.2:8080:3000/TCP", true),
            ("8080:80", "8080:80/udp", false),
            ("8080:80", "0.0.0.0:8080:80", true),
            ("8080:80", "[::]:8080:80", false),
            ("0.0.0.0:8080:80", "[::]:8080:80", false),
            ("[::1]:8080:80", "[::]:8080:80", true),
            ("8080:80", "127.0.0.1:8080:80", false),
            ("127.0.0.1:8080:80", "0.0.0.0:8080:80", true),
            ("192.168.1.5:8080:80", "8080:80", false),
            ("192.168.1.5:8080:80", "192.168.1.5:8080:81", true),
            ("[::1]:8080:80", "[::1]:8080:80", true),
            ("[::1]:8080:80", "[fd00::5]:8080:80", false),
            ("[fd00::5]:8080:80", "0.0.0.0:8080:80", false),
            ("9000-9002:1-3", "9002:80", true),
            ("9000-9002:1-3", "9003:80", false),
        ] {
            assert_eq!(claim(one).meets(&claim(other)), meets, "{one} and {other}");
            assert_eq!(claim(other).meets(&claim(one)), meets, "{other} and {one}");
        }

        // Without a WireGuard address a service listens everywhere, and so does the proxy.
        let bare = Mapping::parse("8080:80").unwrap().claim(None).unwrap();
        for one in ["127.0.0.1:8080:80", "[::]:8080:80", "0.0.0.0:8080:80", "[::1]:8080:80"] {
            assert!(bare.meets(&claim(one)), "{one}");
        }
    }

    #[test]
    fn a_range_names_each_holder_once() {
        let machine = with_proxy(vec![
            blog(Rest::Runs, tcp(ON_WIREGUARD, 81)),
            blog(Rest::Runs, tcp(ON_WIREGUARD, 83)),
            Held::sure(Holder::Database("main".into()), tcp(ON_WIREGUARD, 82)),
        ]);

        assert_eq!(
            said(&machine, &["80-443:80-443"]),
            [
                "Port 80 on vps belongs to the proxy. Leave it out of 80-443:80-443 under ports of web.",
                "Port 81 on vps belongs to Blog. Leave it out of 80-443:80-443 under ports of web.",
                "Port 82 on vps belongs to the database main. Leave it out of 80-443:80-443 under ports of web.",
            ]
        );
        assert!(said(&machine, &["84-442:84-442"]).is_empty());
    }

    #[test]
    fn a_port_the_engine_picks_is_never_judged() {
        let machine = Machine {
            limit: Limit::of(Runtime::Podman, Some(UNPRIVILEGED), None, WEB[0]),
            ..with_proxy(Vec::new())
        };
        for port in ["127.0.0.1::81", "0:80", "443-80:443-80", "80:80/sctp"] {
            assert!(said(&machine, &[port]).is_empty(), "{port}");
        }
        assert!(judged(&machine, "services: {web: {image: x, ports: [{target: 80}]}}").is_empty());
        for port in ["80", "79-80:79-80"] {
            assert_eq!(said(&machine, &[port]).len(), 1, "{port}");
        }
    }

    #[test]
    fn what_needs_root_depends_on_the_machine() {
        let (podman, docker) = (Runtime::Podman, Runtime::Docker);
        let limits = |runtime, read, pushed, lowest| {
            let limit = Limit::of(runtime, read, pushed, lowest);
            (limit.refused, limit.doubted)
        };
        // With a proxy, whatever an older check read.
        for read in [None, Some(80), Some(1024)] {
            assert_eq!(limits(podman, read, Some(true), 80), (80, 80));
            assert_eq!(limits(podman, read, Some(true), 25), (25.min(read.unwrap_or(25)), 25));
        }
        assert_eq!(limits(podman, Some(53), Some(true), 80), (53, 80));
        assert_eq!(limits(podman, None, Some(false), 80), (0, 1024));
        assert_eq!(limits(podman, Some(80), Some(false), 80), (0, 80));
        assert_eq!(limits(podman, Some(1024), None, 80), (1024, 1024));
        assert_eq!(limits(podman, Some(0), None, 80), (0, 0));
        assert_eq!(limits(podman, None, None, 80), (0, 1024));
        assert_eq!(limits(docker, Some(1024), None, 80), (0, 1024));
        assert_eq!(limits(docker, Some(0), None, 80), (0, 0));
        assert_eq!(limits(docker, None, None, 80), (0, 0));

        let on = |runtime, read, pushed| Machine {
            runtime,
            limit: Limit::of(runtime, read, pushed, 80),
            ..vps()
        };
        assert_eq!(
            said(&on(podman, None, Some(true)), &["25:25", "500:500"]),
            [
                "Port 25 on vps needs root: Podman there opens ports from 80 up. If you changed that limit, \
                 check the server again. Write 8025:25 under ports of web."
            ]
        );
        assert_eq!(
            said(&on(podman, None, None), &["500:500/udp", "1024:1024"]),
            [
                "Port 500/udp on vps may need root: Podman usually opens ports from 1024 up only. \
                 Check the server, then the hub knows."
            ]
        );
        assert_eq!(
            said(&on(docker, Some(1024), None), &["500:500"]),
            ["Port 500 on vps may need root: Docker usually opens ports from 1024 up only."]
        );
        assert_eq!(
            said(&on(podman, Some(1024), Some(false)), &["500:500"]),
            ["Port 500 on vps may need root: Podman usually opens ports from 1024 up only."]
        );
        // Between what the check read and what the proxy needs.
        let between = judged(&on(podman, Some(60), Some(true)), &web(&["70:70", "59:59"]));
        assert_eq!(severities(&between), [Severity::Warning, Severity::Error]);
        let unknown = Machine {
            name: "this machine".into(),
            is_server: false,
            ..on(podman, None, None)
        };
        assert_eq!(
            said(&unknown, &["500:500"]),
            [
                "Port 500 on this machine may need root: Podman usually opens ports from 1024 up only. \
                 Add this machine under Servers, then the hub can check."
            ]
        );
    }

    #[test]
    fn a_port_twice_in_a_file_is_said_at_the_second_one() {
        let yaml = "services:\n  web:\n    image: x\n    depends_on: [api]\n    ports: ['8080:80']\n  api:\n    image: x\n    ports:\n      - '9000:1'\n      - '8080:3000'\n";
        let findings = judged(&vps(), yaml);
        assert_eq!(
            findings,
            [Finding {
                severity: Severity::Error,
                service: Some("api".into()),
                other: Some("web".into()),
                line: Some(10),
                block_line: Some(5),
                port: 8080,
                message: "Port 8080 is published twice, by web and by api. Write 8081:3000 under ports of api.".into(),
            }]
        );

        let docker = Machine {
            runtime: Runtime::Docker,
            ..vps()
        };
        let twice = "Port 8080 is published twice by web. Write 8081:80 under ports of web.";
        // One port on IPv4 and IPv6 is written like this, and each may lead somewhere else.
        for both in [
            ["0.0.0.0:8080:80", "[::]:8080:80"],
            ["0.0.0.0:8080:80", "[::]:8080:81"],
            ["8080:80", "[::]:8080:80"],
        ] {
            assert!(
                said(&vps(), &both).is_empty() && said(&docker, &both).is_empty(),
                "{both:?}"
            );
        }
        assert_eq!(
            said(&vps(), &["[::1]:8080:80", "[::]:8080:81"]),
            ["Port 8080 is published twice by web. Write [::]:8081:81 under ports of web."]
        );
        for repeated in [["8080:80", "8080:80"], ["8079-8081:79-81", "8080:80"]] {
            assert!(said(&vps(), &repeated).is_empty(), "{repeated:?}");
            assert_eq!(said(&docker, &repeated).len(), 1, "{repeated:?}");
        }
        assert_eq!(said(&docker, &["8080:80", "8080:80"]), [twice]);
        assert_eq!(
            said(&vps(), &["8080:81", "8080:80"]),
            [twice],
            "two ports in the container"
        );
        assert_eq!(said(&vps(), &["0.0.0.0:8080:80", "8080:80"]), [twice]);
        assert!(said(&docker, &["8080:80", "8080:80/udp", "127.0.0.1:8080:80"]).is_empty());
    }

    #[test]
    fn what_a_good_deploy_proved_is_not_refused() {
        let held = vec![
            Held::sure(Holder::Hub, tcp(At::Everywhere, 8000)),
            Held::sure(Holder::Database("main".into()), tcp(ON_WIREGUARD, 5432)),
            blog(Rest::Runs, tcp(ON_WIREGUARD, 9000)),
        ];
        let ports = ["8000:80", "5432:5432", "500:500", "9000:9000"];
        let machine = |ran: &[(&str, &str)], rest| Machine {
            limit: Limit::of(Runtime::Podman, Some(UNPRIVILEGED), None, 80),
            proven: ran
                .iter()
                .map(|(service, port)| {
                    let claim = Mapping::parse(port).unwrap().claim(Some(WIREGUARD)).unwrap();
                    ((*service).to_owned(), claim)
                })
                .collect(),
            rest: Some(rest),
            ..with_proxy(held.clone())
        };
        let of = |machine: &Machine| severities(&judged(machine, &web(&ports)));
        let (error, warning) = (Severity::Error, Severity::Warning);

        assert_eq!(of(&machine(&[], Rest::Runs)), [error; 4]);
        let ran = ports.map(|port| ("web", port));
        assert_eq!(of(&machine(&ran, Rest::Runs)), [warning, warning, warning, error]);
        // The database may have been made while it was stopped.
        assert_eq!(of(&machine(&ran, Rest::Stopped)), [warning, error, warning, error]);
        // Somewhere else it proved nothing.
        let elsewhere = [("web", "127.0.0.1:5432:5432"), ("web", "127.0.0.1:500:500")];
        assert_eq!(of(&machine(&elsewhere, Rest::Runs)), [error; 4]);
        assert_eq!(
            machine(&ran, Rest::Runs)
                .judge_name(5432, Protocol::Tcp)
                .unwrap()
                .severity,
            warning
        );

        let pair = "services:\n  web: {image: x, ports: ['7000:1']}\n  job: {image: x, ports: ['7000:2']}\n";
        let twice = |ran: &[(&str, &str)]| severities(&judged(&machine(ran, Rest::Runs), pair));
        assert_eq!(twice(&[("web", "7000:1")]), [error], "one says nothing about two");
        assert_eq!(twice(&[("web", "7000:1"), ("web", "7000:2")]), [error]);
        let proven = [("web", "7000:1"), ("job", "7000:2")];
        assert_eq!(twice(&proven), [warning]);

        // Nothing about the next port, nor about a third one.
        let range =
            "services:\n  web: {image: x, ports: ['7000-7001:1-2']}\n  job: {image: x, ports: ['7000-7001:1-2']}\n";
        let findings = judged(&machine(&proven, Rest::Runs), range);
        assert_eq!(severities(&findings), [error]);
        assert!(
            findings[0]
                .message
                .starts_with("Port 7001 is published twice, by web and by job.")
        );
        let third = format!("{pair}  third: {{image: x, ports: ['7000:3']}}\n");
        let findings = judged(&machine(&proven, Rest::Runs), &third);
        assert_eq!(severities(&findings), [warning, error, error]);

        // Every address includes each one, and not the other way round.
        let wide = machine(&[("web", "0.0.0.0:5432:80")], Rest::Runs);
        assert_eq!(wide.judge_name(5432, Protocol::Tcp).unwrap().severity, warning);
        let narrow = machine(&[("web", "5432:80")], Rest::Runs);
        assert_eq!(severities(&judged(&narrow, &web(&["0.0.0.0:5432:80"]))), [error]);
    }

    #[test]
    fn a_warning_hides_no_error_and_no_foreign_name() {
        let proven = Machine {
            held: vec![Held::sure(Holder::Database("main".into()), tcp(ON_WIREGUARD, 5432))],
            proven: vec![("web".into(), tcp(ON_WIREGUARD, 5432))],
            rest: Some(Rest::Runs),
            ..vps()
        };
        assert_eq!(
            said(&proven, &["5432:1", "5432:2"]),
            [
                "Port 5432 on vps belongs to the database main.",
                "Port 5432 is published twice by web. Write 5433:2 under ports of web.",
            ]
        );

        let name = |hostname: &str| Name {
            service_id: 2,
            service: "Notes".into(),
            hostname: hostname.into(),
            managed: false,
            arrives: false,
            claim: tcp(ON_WIREGUARD, 500),
        };
        let led = Machine {
            limit: Limit::of(Runtime::Podman, None, None, 80),
            led: vec![name("late.lan"), name("old.lan")],
            ..vps()
        };
        assert_eq!(
            said(&led, &["500:80"]),
            [
                "Port 500 on vps may need root: Podman usually opens ports from 1024 up only. \
                 Check the server, then the hub knows.",
                "late.lan and old.lan of Notes lead to port 500 on vps, which Shop publishes. \
                 Change that port, or the names open Shop.",
            ]
        );
    }

    #[test]
    fn a_line_with_a_variable_is_not_written_out_in_the_advice() {
        let said = |port: &str| {
            let yaml = format!("services:\n  web:\n    image: x\n    ports: {port}\n");
            let env = BTreeMap::from([
                ("PORT".to_owned(), "80".to_owned()),
                ("IP".to_owned(), "10.213.7.2".to_owned()),
            ]);
            let stack = Stack::parse("x", &yaml, &env).unwrap();
            let findings = with_proxy(Vec::new()).judge(&stack, &places(&yaml));
            let (_, advice) = findings[0].message.split_once("the proxy. ").unwrap();
            advice.to_owned()
        };

        assert_eq!(
            said("['${PORT}:3000']"),
            "Port 8080 is free: change it in the environment."
        );
        assert_eq!(
            said("['${IP}:80:3000']"),
            "Port 8080 is free: write it in place of 80 under ports of web."
        );
        assert_eq!(said("['${PORT}-90:80-90']"), "Leave port 80 out of that range.");
        assert_eq!(said("[&page '80:3000']"), "Port 8080 is free.");
        assert_eq!(said("['80:3000']"), "Write 8080:3000 under ports of web.");
    }

    #[test]
    fn the_advised_port_is_free_by_every_rule() {
        let machine = Machine {
            limit: Limit::of(Runtime::Podman, Some(UNPRIVILEGED), None, 80),
            names: vec![tcp(ON_WIREGUARD, 9004)],
            ..with_proxy(vec![
                blog(Rest::Runs, tcp(ON_WIREGUARD, 9000)),
                blog(Rest::Stopped, tcp(ON_WIREGUARD, 9001)),
                Held::sure(Holder::Database("main".into()), tcp(ON_WIREGUARD, 9003)),
                blog(Rest::Runs, tcp(ON_WIREGUARD, 65535)),
                blog(Rest::Runs, tcp(ON_WIREGUARD, 1000)),
            ])
        };
        assert_eq!(
            said(&machine, &["9000:80", "9002:80"]),
            ["Port 9000 on vps belongs to Blog. Write 9005:80 under ports of web."]
        );
        // One above it would need root as well.
        assert_eq!(
            said(&machine, &["1000:80"]),
            ["Port 1000 on vps belongs to Blog. Write 9002:80 under ports of web."]
        );
        assert_eq!(
            said(&machine, &["65535:80"]),
            ["Port 65535 on vps belongs to Blog."],
            "there is none above"
        );
    }

    #[test]
    fn a_holder_says_how_its_port_becomes_free() {
        let port = tcp(ON_WIREGUARD, 8080);
        let said = |rest, names: &[&str], port: Claim| {
            let names = names.iter().map(|name| ((*name).to_owned(), port)).collect();
            let by = Holder::Service {
                name: "Blog".into(),
                rest,
                names,
            };
            let machine = Machine {
                held: vec![Held::sure(by, port)],
                ..vps()
            };
            machine.judge_name(8080, Protocol::Http).unwrap().message
        };

        assert_eq!(
            said(Rest::Runs, &["blog.lan"], port),
            "Port 8080 on vps belongs to Blog."
        );
        assert_eq!(
            said(Rest::Failed, &[], port),
            "Port 8080 on vps belongs to Blog. Blog has failed: change it there and deploy, or stop Blog, \
             then saving the change is enough."
        );
        assert_eq!(
            said(Rest::Failed, &["blog.lan"], port),
            "Port 8080 on vps belongs to Blog. Blog has failed: change it there and in its name blog.lan and \
             deploy, or stop Blog, then saving the change is enough."
        );
        for (names, there) in [
            (&[][..], "there"),
            (&["blog.lan"], "there and in its name blog.lan"),
            (&["www.lan", "blog.lan"], "there and in its names blog.lan and www.lan"),
            (&["a.lan", "b.lan", "c.lan"], "there and in its 3 names"),
        ] {
            assert_eq!(
                said(Rest::Stopped, names, port),
                format!(
                    "Port 8080 on vps belongs to Blog. Blog is stopped and keeps the port until you change it \
                     {there} or delete Blog."
                )
            );
        }
    }

    #[test]
    fn a_free_port_is_looked_for_up_to_the_last_one() {
        let mut free = Free {
            machine: "vps".into(),
            taken: BTreeSet::from([8080, 8081, 8083, 65534, 65535]),
            lowest: 4096,
        };
        assert_eq!(free.take(8080), Ok(8082));
        assert_eq!(free.take(8080), Ok(8084), "nobody gets one twice");
        assert_eq!(free.take(3000), Ok(4096), "nor one the engine won't open");
        assert_eq!(
            free.take(65534).unwrap_err(),
            "No port from 65534 up is free on vps. Change one of a service there first."
        );
    }

    #[test]
    fn what_two_have_in_common_is_the_narrower_of_their_addresses() {
        let claim = |port: &str| Mapping::parse(port).unwrap().claim(Some(WIREGUARD)).unwrap();
        for (wide, narrow) in [
            ("0.0.0.0:8080:80", "127.0.0.1:8080:80"),
            ("[::]:8080:80", "[::1]:8080:80"),
            ("0.0.0.0:8080:80", "8080:80"),
        ] {
            let shared = Some(claim(narrow));
            assert_eq!(claim(wide).shared_with(&claim(narrow)), shared, "{wide}");
            assert_eq!(claim(narrow).shared_with(&claim(wide)), shared, "{narrow}");
        }
        let everywhere = tcp(At::Everywhere, 8080);
        assert_eq!(
            everywhere.shared_with(&claim("[::]:8080:80")),
            Some(claim("[::]:8080:80"))
        );
        assert_eq!(
            claim("0.0.0.0:8080:80").shared_with(&everywhere),
            Some(claim("0.0.0.0:8080:80"))
        );
    }

    #[test]
    fn the_hub_on_ipv6_alone_leaves_ipv4_to_others() {
        let on = |listens: &str| Machine {
            held: hub_itself(&[listens.to_owned()]),
            ..vps()
        };
        let refused = |machine: &Machine, port: &str| !said(machine, &[port]).is_empty();

        assert!(!refused(&on("[::]:8000"), "127.0.0.1:8000:80"));
        assert!(refused(&on("[::]:8000"), "[::1]:8000:80"));
        for port in ["127.0.0.1:8000:80", "[::1]:8000:80"] {
            assert!(refused(&on("0.0.0.0:8000"), port), "{port}");
        }
    }

    #[test]
    fn the_names_of_one_service_on_one_port_are_said_together() {
        let name = |service_id: u64, hostname: &str, managed: bool| Name {
            service_id,
            service: if service_id == 2 { "Notes" } else { "Wiki" }.into(),
            hostname: hostname.into(),
            managed,
            arrives: false,
            claim: tcp(ON_WIREGUARD, 8095),
        };
        let machine = Machine {
            led: vec![
                name(2, "a.lan", false),
                name(3, "wiki.lan", false),
                name(2, "b.lan", false),
                name(2, "c.lan", false),
                name(2, "lab-notes-abc.internal", true),
            ],
            ..vps()
        };

        assert_eq!(
            said(&machine, &["8095:80"]),
            [
                "3 names of Notes lead to port 8095 on vps, which Shop publishes. \
                 Change that port, or the names open Shop.",
                "wiki.lan of Wiki leads to port 8095 on vps, which Shop publishes. \
                 Change that port, or the name opens Shop.",
                "lab-notes-abc.internal of Notes leads to port 8095 on vps, which Shop publishes. \
                 Until Notes is deployed with another port, the name opens Shop.",
            ]
        );
    }
}
