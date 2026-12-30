//! The reverse proxies as the database sees them: which routes each one serves, the
//! certificates it needs, the names its DNS server answers, and the DNS records that point a
//! public domain at its proxy.

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr};
use std::pin::Pin;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use hub_ops::proxy::{self, Bind, Dns, Protocol, Relay, Route, Scope, SignIn, Upstream};
use hub_ops::wireguard::{self, Install};
use laravel::db;
use laravel::model::{create, update};
use laravel::str::Uuid;
use laravel::task;
use laravel::time::Timestamp;
use laravel::validation::invalid;
use tokio::sync::Notify;

use crate::config::hub::Hub;
use crate::models::{
    Deployment, DnsProvider, HeldPorts, ManagedDnsRecord, Outpost, Project, Proxy, Server, Service, ServiceDomain,
    ToldGuard, ToldGuards, parse_env,
};
use crate::support::authentik_setup::ReadyAuthentik;
use crate::support::dns::{self, ProviderKind, RecordInput, Srv, Zone};
use crate::support::guards::NoAnswer;
use crate::support::middlewares::{ForRoute, Pick};
use crate::support::operations::{self, BEAT};
use crate::support::proxy_ports::{Finding, Listener, Severity, Taken};
use crate::support::routing::{self, Claim};
use crate::support::{
    authentik, catalog, certificates, databases, guards, machines, middlewares, port_pairs, proxy_logs, proxy_ports,
};

/// Pushes every route of the proxy to its server and records how that went. Pushes of one proxy
/// take turns, and each reads the routes once it has its turn: an older push that took long can
/// never write over a newer one, which would open a domain that was just guarded.
pub async fn sync(hub: &Hub, proxy: &mut Proxy) -> laravel::Result<Result<String, String>> {
    sync_when(hub, proxy, NoAnswer::TakesItAway).await
}

/// `sync`, saying what it means when an Authentik that guards its domains can't be looked at. The DNS
/// servers hear of it when that opened or lost a port they pass people on to.
pub async fn sync_when(hub: &Hub, proxy: &mut Proxy, no_answer: NoAnswer) -> laravel::Result<Result<String, String>> {
    let (hub, id) = (hub.clone(), proxy.id);

    in_a_task(proxy, Box::pin(async move { push_and_tell(&hub, id, no_answer).await })).await
}

/// `sync` for whoever tells the DNS servers next in any case.
async fn sync_alone(hub: &Hub, proxy: &mut Proxy) -> laravel::Result<Result<String, String>> {
    let (hub, id) = (hub.clone(), proxy.id);

    in_a_task(
        proxy,
        Box::pin(async move { push_in_turn(&hub, id, NoAnswer::TakesItAway).await }),
    )
    .await
}

type Push = Pin<Box<dyn Future<Output = laravel::Result<Result<String, String>>> + Send>>;

/// Boxed: a push is large, and so would be everything that awaits one.
async fn in_a_task(proxy: &mut Proxy, push: Push) -> laravel::Result<Result<String, String>> {
    let id = proxy.id;
    // A task of its own, so someone leaving the page doesn't stop a push halfway...
    let outcome = task::spawn(push).await?;
    // Somebody may have removed it while this waited for its turn.
    if Proxy::find(id).await?.is_none() {
        return Ok(Err("The proxy was removed meanwhile.".into()));
    }
    let outcome = outcome?;
    proxy.refresh().await?;

    Ok(outcome)
}

async fn push_and_tell(hub: &Hub, id: u64, no_answer: NoAnswer) -> laravel::Result<Result<String, String>> {
    let before = local_ports(id).await?;
    let mut output = match push_in_turn(hub, id, no_answer).await? {
        Ok(output) => output,
        Err(error) => return Ok(Err(error)),
    };
    if local_ports(id).await? == before {
        return Ok(Ok(output));
    }

    let others = Proxy::query().filter(Proxy::dns.eq(true)).filter(Proxy::id.ne(id));
    for other in others.get().await? {
        if let Err(error) = push_in_turn(hub, other.id, no_answer).await? {
            output.push_str(&format!("\n! {}", not_told(&other, &error).await?));
        }
    }

    Ok(Ok(output))
}

/// The raw ports of a proxy's local names, by domain: whether it said that it has each, and whether
/// something else does. The DNS servers go by these.
async fn local_ports(id: u64) -> laravel::Result<BTreeMap<u64, (bool, bool)>> {
    let names = local_names().await?;

    Ok(names
        .iter()
        .filter(|name| name.proxy.id == id && name.domain.protocol != "http")
        .map(|name| (name.domain.id, (name.is_opened(), name.is_held())))
        .collect())
}

async fn not_told(proxy: &Proxy, error: &str) -> laravel::Result<String> {
    let server = Server::find_or_fail(proxy.server_id).await?;

    Ok(format!(
        "{}'s DNS server didn't take the new names: {error}",
        server.name
    ))
}

/// How long a push waits for the ones before it. One can take this long when its server is slow
/// to pull Traefik.
const TURN_PATIENCE: Duration = Duration::from_secs(15 * 60);
const TURN_POLL: Duration = Duration::from_millis(250);

/// A push that can't say it is alive for this long stops, before another process takes over.
const TURN_LOST: Duration = Duration::from_secs(90);

async fn push_in_turn(hub: &Hub, id: u64, no_answer: NoAnswer) -> laravel::Result<Result<String, String>> {
    let hub = hub.clone();
    let outcome = in_turn(id, |pusher| async move { push(&hub, id, &pusher, no_answer).await }).await?;

    Ok(outcome.and_then(|outcome| outcome))
}

/// Does `work` on a proxy while nobody pushes to it. It is told who holds the turn. `Err` when the
/// turn doesn't come or is lost.
pub async fn in_turn<T, W>(id: u64, work: impl FnOnce(String) -> W) -> laravel::Result<Result<T, String>>
where
    W: Future<Output = laravel::Result<T>>,
{
    let Some(pusher) = take_turn(id).await? else {
        return Ok(Err(
            "Earlier updates of this proxy are still running. Sync it again when they are done.".into(),
        ));
    };
    let mine = || {
        Proxy::query()
            .filter(Proxy::id.eq(id))
            .filter(Proxy::pusher.eq(pusher.as_str()))
    };

    let lost = Notify::new();
    let last_seen = Mutex::new(Instant::now());
    let beat = async || {
        let turn = mine();
        let kept = update!(turn {
            pusher_seen_at: laravel::now()
        })
        .await;
        // Not told by the beat's row count: MariaDB leaves out rows that already held the value.
        let still_mine = match kept {
            Ok(_) => mine().exists().await,
            Err(error) => Err(error),
        };
        let mut last_seen = last_seen.lock().unwrap_or_else(PoisonError::into_inner);
        match still_mine {
            Ok(true) => *last_seen = Instant::now(),
            Ok(false) => lost.notify_one(),
            Err(_) if last_seen.elapsed() >= TURN_LOST => lost.notify_one(),
            Err(_) => {}
        }
        still_mine.map(drop)
    };
    let work = async {
        task::select! {
            outcome = work(pusher.clone()) => outcome.map(Ok),
            () = lost.notified() => Ok(Err("Another update of this proxy took over.".to_owned())),
        }
    };
    let outcome = operations::alive(Some(pusher.clone()), BEAT, beat, work).await;

    let turn = mine();
    update!(turn {
        pusher: None,
        pusher_seen_at: None,
    })
    .await?;

    outcome
}

/// Waits until nobody pushes to the proxy and claims it. `None` when that takes too long.
async fn take_turn(id: u64) -> laravel::Result<Option<String>> {
    let pusher = operations::runner();
    let deadline = Instant::now() + TURN_PATIENCE;

    while Instant::now() < deadline {
        let proxy = Proxy::find_or_fail(id).await?;
        let turn = Proxy::query().filter(Proxy::id.eq(id));
        let free = match &proxy.pusher {
            None => Some(turn.filter(Proxy::pusher.is_null())),
            Some(theirs) if operations::is_cut_off(Some(theirs), proxy.pusher_seen_at, proxy.updated_at) => {
                Some(turn.filter(Proxy::pusher.eq(theirs.as_str())))
            }
            Some(_) => None,
        };
        if let Some(turn) = free {
            let taken = update!(turn {
                pusher: Some(pusher.clone()),
                pusher_seen_at: laravel::now(),
            })
            .await?;
            if taken == 1 {
                return Ok(Some(pusher));
            }
        }
        task::sleep(TURN_POLL).await;
    }

    Ok(None)
}

async fn push(hub: &Hub, id: u64, pusher: &str, no_answer: NoAnswer) -> laravel::Result<Result<String, String>> {
    let mut proxy = Proxy::find_or_fail(id).await?;
    let server = Server::find_or_fail(proxy.server_id).await?;
    guards::look_on(hub, proxy.id, no_answer).await?;
    let outcome = match config_with_guards(&proxy, &server).await? {
        Ok(Told {
            mut config,
            guards,
            rules,
            notes: left_out,
        }) => {
            let yielded = leave_ports_of_services(&mut config, &server).await?;
            // A route may be older than the Authentik that has its address now. The others still go
            // out: they may close domains, and taking this one away closes the hole it is.
            let refused = guards::refused_routes(&config).await?;
            // Written before the server hears of it: a push that fails may have arrived...
            let told = proxy.guards.clone().unwrap_or_default().trying(&guards, &rules);
            record_guards(id, pusher, told).await?;
            let mut notes: String = config
                .routes
                .iter()
                .filter(|route| route.sign_in == Some(SignIn::Unavailable))
                .map(|route| {
                    format!(
                        "! {} answers 503: no Authentik was seen where it would be asked for the sign-in. The hub looks again every minute\n",
                        route.hostname
                    )
                })
                .collect();
            notes.push_str(&left_out);
            notes.push_str(&yielded);
            let mut held = HeldPorts::default();
            for (id, reason) in refused {
                held.domains.push(id);
                // A LAN port that also listened on that address keeps the LAN side...
                if config.keep_off_wireguard(id) {
                    if let Some(route) = config.routes.iter().find(|route| route.id == id) {
                        notes.push_str(&format!("! {} answers on the LAN only. {reason}\n", route.hostname));
                    }
                    continue;
                }
                config.routes.retain(|route| {
                    if route.id == id {
                        notes.push_str(&format!("! {} isn't served. {reason}\n", route.hostname));
                    }
                    route.id != id
                });
            }
            for route in config.unserved() {
                notes.push_str(&format!(
                    "! {} isn't served on port {}: the proxy has no address for it\n",
                    route.hostname, route.public_port
                ));
            }
            if let Some(logs) = &config.access_logs {
                notes.push_str(&format!("access logs → Grafana's Loki at {}\n", logs.endpoint));
            }
            let applied = config.apply(&server.ssh(hub)).await;
            if let Ok(applied) = &applied {
                record_guards(id, pusher, ToldGuards::took(guards, rules)).await?;
                held.domains.extend(&applied.off_wireguard);
                held.domains.sort_unstable();
                held.domains.dedup();
                held.relays = applied.dropped_relays.iter().copied().collect();
                let opened = config
                    .routes
                    .iter()
                    .filter(|route| route.protocol != Protocol::Http && !held.domains.contains(&route.id))
                    .map(|route| (route.id, i64::from(route.public_port)));
                held.opened = Some(opened.collect());
                let turn = Proxy::query().filter(Proxy::id.eq(id)).filter(Proxy::pusher.eq(pusher));
                update!(turn {
                    off_wireguard: Some(held)
                })
                .await?;
            }
            applied
                .map(|applied| format!("{notes}{}", applied.output))
                .map_err(|error| machines::said(&error))
        }
        Err(error) => Err(error),
    };

    let (status, detail) = match &outcome {
        Ok(output) => ("running", output.clone()),
        Err(error) => ("failed", error.clone()),
    };
    update!(proxy {
        status,
        status_detail: Some(detail),
        synced_at: Some(Timestamp::now()),
    })
    .await?;

    Ok(outcome)
}

/// Leaves the WireGuard side of a LAN port to a service of the machine that holds it, also while that
/// is stopped: Traefik holding the port would keep it from starting again. The same for a port that a
/// name of another service leads to, which would open this route. One line for each.
async fn leave_ports_of_services(config: &mut proxy::Proxy, server: &Server) -> laravel::Result<String> {
    let Some(address) = config.wg_address.map(Bind::Address) else {
        return Ok(String::new());
    };
    let shared: Vec<Route> = config
        .routes
        .iter()
        .filter(|route| route.protocol != Protocol::Http && route.scope == Scope::Lan)
        .filter(|route| config.bind_addresses(route).contains(&address))
        .cloned()
        .collect();
    if shared.is_empty() {
        return Ok(String::new());
    }

    let owners: BTreeMap<u64, Option<u64>> = ServiceDomain::query()
        .filter(ServiceDomain::id.is_in(shared.iter().map(|route| route.id).collect::<Vec<_>>()))
        .get()
        .await?
        .into_iter()
        .map(|domain| (domain.id, domain.service_id))
        .collect();
    let taken = match config.wg_address {
        Some(address) => proxy_ports::taken_at(server, address).await?,
        None => Vec::new(),
    };
    let mut notes = String::new();
    for route in shared {
        let owner = owners.get(&route.id).copied().flatten();
        let theirs = taken
            .iter()
            .find(|taken| taken.holds(route.protocol, route.public_port) && !taken.is_by_name_of(owner));
        if let Some(theirs) = theirs {
            let left = match config.keep_off_wireguard(route.id) {
                true => "answers on the LAN only",
                false => "isn't served",
            };
            notes.push_str(&format!(
                "! {} {left}: {} on the WireGuard address\n",
                route.hostname,
                theirs.told(route.protocol, route.public_port)
            ));
        }
    }

    Ok(notes)
}

/// For as long as the turn is this pusher's: whoever took over writes down its own.
async fn record_guards(id: u64, pusher: &str, told: ToldGuards) -> laravel::Result<()> {
    let turn = Proxy::query().filter(Proxy::id.eq(id)).filter(Proxy::pusher.eq(pusher));

    update!(turn { guards: Some(told) }).await.map(drop)
}

/// Whether somebody is pushing to the proxy right now.
pub fn is_being_pushed(proxy: &Proxy) -> bool {
    proxy.pusher.is_some() && !operations::is_cut_off(proxy.pusher.as_deref(), proxy.pusher_seen_at, proxy.updated_at)
}

/// Whether somebody is removing the proxy right now. Its names are moving away, so none may be
/// added or changed there.
pub fn is_leaving(proxy: &Proxy) -> bool {
    proxy.remover.is_some()
        && !operations::is_cut_off(proxy.remover.as_deref(), proxy.remover_seen_at, proxy.updated_at)
}

/// Why none of `proxies` may get or change a name: one of them is on its way out.
async fn why_closed(proxies: &[u64]) -> laravel::Result<Option<String>> {
    for id in proxies {
        let Some(proxy) = Proxy::find(*id).await? else {
            return Ok(Some("its proxy was removed meanwhile. Try again.".into()));
        };
        if is_leaving(&proxy) {
            let server = Server::find_or_fail(proxy.server_id).await?;
            return Ok(Some(format!(
                "the proxy on {} is being removed. Try again when it is gone.",
                server.name
            )));
        }
    }

    Ok(None)
}

/// Installs Traefik on a server. Binding 80 and 443 as the rootless user needs one root
/// change, which the WireGuard helper makes; older helpers are reinstalled first. `Err` says
/// what the person has to do.
pub async fn install(hub: &Hub, server: &Server, acme_email: Option<&str>) -> laravel::Result<Result<String, String>> {
    if let Some(refusal) = server.podman_only("The proxy") {
        return Ok(Err(refusal));
    }
    // A stopped service has its port still, and its next deploy would find the proxy there.
    if let Some(finding) = Box::pin(proxy_ports::finding_for_new_proxy(server)).await? {
        return Ok(Err(finding.message));
    }
    let ssh = server.ssh(hub);
    if !wireguard::helper_opens_ports(&ssh).await {
        match wireguard::install(&ssh).await {
            Ok(Install::Installed(_)) => {}
            Ok(Install::NeedsRoot { command, reason }) => {
                return Ok(Err(format!(
                    "The proxy on {} needs root once to open ports 80 and 443. On the server, run:\n{command}\n\nThen try again. ({reason})",
                    server.name
                )));
            }
            Err(error) => return Ok(Err(format!("{}: {error}", server.name))),
        }
    }

    let mut proxy = create!(Proxy {
        server: server,
        acme_email: acme_email,
    })
    .await?;

    Ok(sync(hub, &mut proxy)
        .await?
        .map_err(|error| format!("Traefik didn't start on {}: {error}", server.name)))
}

/// Drops a proxy that no longer runs, with everything the hub kept for it. The services' own
/// .internal names move to another proxy on their next deploy; every other name must have moved
/// already. One line for each proxy that didn't hear of it.
pub async fn forget(hub: &Hub, proxy: Proxy) -> laravel::Result<Vec<String>> {
    let proxy_id = proxy.id;
    let domains = ServiceDomain::query()
        .filter(ServiceDomain::proxy_id.eq(proxy_id))
        .filter(ServiceDomain::managed.eq(true))
        .get()
        .await?;
    let removed = domains.clone();
    for domain in domains {
        domain.delete().await?;
    }
    authentik::forget_guards_later(hub, removed)?;
    let gone = proxy.clone();
    proxy.delete().await?;
    let mut missed = Vec::new();
    if gone.dns {
        // Those it passed names on to stop believing what it says about who asks.
        missed = sync_served_through(hub, &gone).await?;
    }
    // It serves no names any more, so this drops what was signed for them.
    certificates::local(proxy_id, &[]).await?;
    missed.extend(sync_dns_servers(hub, None).await?.missed);

    Ok(missed)
}

/// What came of telling the proxies about a change.
#[derive(Debug, Default)]
pub struct Synced {
    /// What the push to the proxy that serves the changed domain printed.
    pub output: String,
    /// One line for each other DNS server that didn't take the names. The proxy serves what
    /// changed, but whoever asks one of these doesn't hear of it. Nothing to say about a public
    /// name, which they never answer.
    pub missed: Vec<String>,
}

/// Syncs the proxy that serves a changed domain, then every proxy running a DNS server, since
/// each of those answers for every local name. `Err` when the first didn't take it.
pub async fn sync_affected(hub: &Hub, proxy_id: u64) -> laravel::Result<Result<Synced, String>> {
    let mut outcome = Ok(String::new());
    if let Some(mut proxy) = Proxy::find(proxy_id).await? {
        outcome = sync_alone(hub, &mut proxy).await?;
    }
    let missed = sync_dns_servers(hub, Some(proxy_id)).await?.missed;

    Ok(outcome.map(|output| Synced { output, missed }))
}

/// What came of telling the DNS servers.
#[derive(Debug, Default)]
pub struct DnsSynced {
    /// How many there are.
    pub asked: usize,
    /// One line for each that didn't take the names.
    pub missed: Vec<String>,
}

/// Tells every DNS server where the local names lead now, but for the one beside `except`.
pub async fn sync_dns_servers(hub: &Hub, except: Option<u64>) -> laravel::Result<DnsSynced> {
    let mut synced = DnsSynced::default();
    for mut proxy in Proxy::query().filter(Proxy::dns.eq(true)).get().await? {
        if Some(proxy.id) == except {
            continue;
        }
        synced.asked += 1;
        if let Err(error) = sync(hub, &mut proxy).await? {
            synced.missed.push(not_told(&proxy, &error).await?);
        }
    }

    Ok(synced)
}

/// Tells the proxies about every domain `authentik` guards, whether it still can or not.
pub async fn sync_guarded_by(hub: &Hub, authentik: &Service) -> laravel::Result<Result<(), String>> {
    let mut proxy_ids: Vec<u64> = ServiceDomain::query()
        .filter(ServiceDomain::authentik_id.eq(authentik.id))
        .get()
        .await?
        .into_iter()
        .map(|domain| domain.proxy_id)
        .collect();
    proxy_ids.sort_unstable();
    proxy_ids.dedup();

    let mut outcome = Ok(());
    for id in proxy_ids {
        outcome = outcome.and(sync_affected(hub, id).await?.map(drop));
    }

    Ok(outcome)
}

/// Drops a service's domains, their DNS records and their guards in Authentik, then updates the
/// proxies that served them.
pub async fn detach(hub: &Hub, service: &Service) -> laravel::Result<()> {
    let domains = ServiceDomain::query()
        .filter(ServiceDomain::service_id.eq(service.id))
        .get()
        .await?;
    let mut proxy_ids: Vec<u64> = domains.iter().map(|domain| domain.proxy_id).collect();
    proxy_ids.sort_unstable();
    proxy_ids.dedup();

    let removed = domains.clone();
    for domain in domains {
        dns::release_all(&domain.dns_owner()).await?;
        domain.delete().await?;
    }
    authentik::forget_guards_later(hub, removed)?;
    for id in proxy_ids {
        let _ = sync_affected(hub, id).await?;
    }

    Ok(())
}

/// Everything the proxy on `server` is told. `Err` says in words why it can't be told anything.
pub async fn config(proxy: &Proxy, server: &Server) -> laravel::Result<Result<proxy::Proxy, String>> {
    Ok(config_with_guards(proxy, server).await?.map(|told| told.config))
}

struct Told {
    config: proxy::Proxy,
    guards: Vec<ToldGuard>,
    /// The fingerprint of what stands in front of each domain that has middlewares.
    rules: BTreeMap<Uuid, String>,
    /// One line for each middleware that can't be built, and each name of another proxy that this one
    /// can't pass on.
    notes: String,
}

/// The domains of a proxy with their middlewares, all from one moment. Read one after the other, a
/// sign-in that takes the place of a password in between would be missing with it.
async fn domains_with_rules(proxy: &Proxy) -> laravel::Result<Vec<(ServiceDomain, Vec<Pick>)>> {
    db::transaction(async |_| {
        let mut found = Vec::new();
        for domain in ServiceDomain::query()
            .filter(ServiceDomain::proxy_id.eq(proxy.id))
            .order_by(ServiceDomain::id.asc())
            .get()
            .await?
        {
            let rules = middlewares::of(domain.id).await?;
            found.push((domain, rules));
        }
        Ok(found)
    })
    .await
}

async fn config_with_guards(proxy: &Proxy, server: &Server) -> laravel::Result<Result<Told, String>> {
    let domains = domains_with_rules(proxy).await?;

    let mut routes = Vec::new();
    let mut certified = Vec::new();
    let mut certificates = Vec::new();
    let mut guards = Vec::new();
    let mut told_rules = BTreeMap::new();
    let mut rule_notes = String::new();
    for (domain, picks) in domains {
        let (upstream, upstream_https) = match domain.service_id {
            Some(id) => {
                let service = Service::find_or_fail(id).await?;
                let Some(upstream) = upstream(&service).await? else {
                    return Ok(Err(format!(
                        "{} runs on a machine without a WireGuard address",
                        service.name
                    )));
                };
                (upstream.into(), false)
            }
            None => match domain.target_host.as_deref().and_then(Upstream::parse) {
                Some(address) => (address, domain.target_https),
                None => return Ok(Err(format!("{} has no address to route to", domain.hostname))),
            },
        };
        let protocol = Protocol::parse(&domain.protocol).unwrap_or(Protocol::Http);
        let guard = guards::wanted(&domain).await?.guard();
        let sign_in = guard.as_ref().map(|guard| match &guard.asks {
            Some(outpost) => SignIn::Outpost(outpost.address),
            None => SignIn::Unavailable,
        });
        guards.extend(guard);
        let rules = match protocol {
            Protocol::Http => middlewares::for_route(&domain.hostname, &picks),
            _ => ForRoute::default(),
        };
        told_rules.extend(rules.fingerprint().map(|rules| (domain.uuid, rules)));
        rule_notes.push_str(&rules.notes);
        let scope = domain.scope_kind();
        let mut hub_certificate = false;
        if protocol == Protocol::Http {
            if scope == Scope::Public {
                if let Some(wildcard) = covering_wildcard(&domain.hostname).await? {
                    hub_certificate = true;
                    if !certificates.iter().any(|(id, _)| *id == wildcard.id) {
                        certificates.push((wildcard.id, wildcard.for_proxy()));
                    }
                }
            } else if !certified.contains(&domain.hostname) {
                certified.push(domain.hostname.clone());
            }
        }
        routes.push(Route {
            id: domain.id,
            hostname: domain.hostname.clone(),
            protocol,
            scope,
            upstream,
            port: u16::try_from(domain.port).unwrap_or_default(),
            public_port: u16::try_from(domain.public_port).unwrap_or_default(),
            hub_certificate,
            upstream_https,
            sign_in,
            middlewares: rules.middlewares,
            closed: rules.closed,
        });
    }

    let mut certificates: Vec<proxy::Certificate> = certificates.into_iter().map(|(_, c)| c).collect();
    for local in certificates::local(proxy.id, &certified).await? {
        certificates.push(local.for_proxy());
    }
    let names = local_names().await?;
    let passed_on = PassedOn::by(proxy, &names).await?;
    let dns = proxy.dns.then(|| Dns {
        upstreams: proxy.upstreams(),
        // What becomes of its own ports turns out in this push, which drops what isn't true then.
        ..answers_with(proxy, &names, &passed_on, |name| {
            name.proxy.id != proxy.id && name.is_held()
        })
    });
    let left_out: String = passed_on
        .left_out
        .iter()
        .filter_map(|(id, reason)| {
            let name = names.iter().find(|name| name.domain.id == *id)?;
            Some(format!(
                "! {} isn't passed on to {}'s network: {reason}\n",
                name.domain.hostname, server.name
            ))
        })
        .collect();

    let config = proxy::Proxy {
        acme_email: proxy.acme_email.clone(),
        routes,
        certificates,
        wg_address: server.wireguard_ip(),
        lan_address: proxy.lan_ip(),
        dns,
        access_logs: proxy_logs::for_proxy(server).await?,
        relayed_by: relayed_by(server, &names).await?,
        relays: passed_on.relays,
        ..proxy::Proxy::default()
    };

    Ok(Ok(Told {
        config,
        guards,
        rules: told_rules,
        notes: rule_notes + &left_out,
    }))
}

/// A raw port a proxy listens on, and the name it is for.
#[derive(Clone, Debug)]
pub struct RawPort {
    pub protocol: Protocol,
    pub port: u16,
    pub bind: Bind,
    pub hostname: String,
    /// The service its name is for.
    pub service_id: Option<u64>,
    /// A LAN port on the WireGuard address that the last push didn't open there: a service or a database
    /// that has it keeps it (`leave_ports_of_services`).
    pub gives_way: bool,
}

/// Every raw port the proxy on `server` holds, those it passes on for others included, as far as
/// the last push says.
pub async fn raw_ports(proxy: &Proxy, server: &Server) -> laravel::Result<Vec<RawPort>> {
    let held = proxy.off_wireguard.clone().unwrap_or_default();
    let config = proxy::Proxy {
        wg_address: server.wireguard_ip(),
        lan_address: proxy.lan_ip(),
        off_wireguard: held.domains.iter().copied().collect(),
        ..proxy::Proxy::default()
    };
    let mut ports = Vec::new();
    for domain in ServiceDomain::query()
        .filter(ServiceDomain::proxy_id.eq(proxy.id))
        .filter(ServiceDomain::protocol.ne("http"))
        .order_by(ServiceDomain::id.asc())
        .get()
        .await?
    {
        let Some(route) = raw_route(&domain).await? else {
            continue;
        };
        // Something else kept a WireGuard-only one out altogether.
        if route.scope == Scope::Internal && held.domains.contains(&domain.id) {
            continue;
        }
        let on_wireguard = config.wg_address.map(Bind::Address);
        for bind in config.bind_addresses(&route) {
            let is_shared = route.scope == Scope::Lan && Some(bind) == on_wireguard;
            // Before its first push by a hub that knows of them, no LAN port was on WireGuard.
            if is_shared && proxy.off_wireguard.is_none() {
                continue;
            }
            let opened = (domain.id, domain.public_port);
            ports.push(RawPort {
                protocol: route.protocol,
                port: route.public_port,
                bind,
                hostname: domain.hostname.clone(),
                service_id: domain.service_id,
                gives_way: is_shared && held.opened.as_ref().is_some_and(|ports| !ports.contains(&opened)),
            });
        }
    }
    if let Some(address) = lan_side(proxy).filter(|_| proxy.dns) {
        let relays = PassedOn::by(proxy, &local_names().await?)
            .await?
            .as_served(proxy)
            .relays;
        ports.extend(
            relays
                .into_iter()
                .filter(|relay| relay.protocol != Protocol::Http)
                .map(|relay| RawPort {
                    protocol: relay.protocol,
                    port: relay.public_port,
                    bind: Bind::Address(address),
                    hostname: relay.hostname,
                    service_id: None,
                    // `PassedOn::by` has left out those a service holds.
                    gives_way: false,
                }),
        );
    }

    Ok(ports)
}

/// The route of a raw domain, without what only a push needs. `None` for one that leads nowhere.
async fn raw_route(domain: &ServiceDomain) -> laravel::Result<Option<Route>> {
    let upstream = match domain.service_id {
        Some(id) => upstream(&Service::find_or_fail(id).await?).await?.map(Upstream::from),
        None => domain.target_host.as_deref().and_then(Upstream::parse),
    };
    let protocol = Protocol::parse(&domain.protocol);

    Ok(upstream.zip(protocol).map(|(upstream, protocol)| Route {
        id: domain.id,
        hostname: domain.hostname.clone(),
        protocol,
        scope: domain.scope_kind(),
        upstream,
        port: u16::try_from(domain.port).unwrap_or_default(),
        public_port: u16::try_from(domain.public_port).unwrap_or_default(),
        hub_certificate: false,
        upstream_https: false,
        sign_in: None,
        middlewares: Vec::new(),
        closed: false,
    }))
}

/// A local name and the proxy that serves it.
pub struct LocalName {
    pub domain: ServiceDomain,
    pub proxy: Proxy,
    pub server: Server,
}

impl LocalName {
    /// Where a machine in the WireGuard network reaches it.
    pub fn on_wireguard(&self) -> Option<Ipv4Addr> {
        self.server.wireguard_ip()
    }

    /// Whether something else has its port on that address, so it leads to another program there.
    pub fn is_held(&self) -> bool {
        let held = self.proxy.off_wireguard.as_ref();

        held.is_some_and(|held| held.domains.contains(&self.domain.id))
    }

    /// Where a device that asks the DNS server beside `asked` on its LAN address reaches it: on
    /// the proxy that serves it when that is in the same home network, else on `asked` itself,
    /// which passes it on.
    pub fn on_lan_of(&self, asked: &Proxy, passed_on: &PassedOn) -> Option<Ipv4Addr> {
        let here = lan_side(asked)?;
        if self.domain.scope_kind() != Scope::Lan {
            return None;
        }

        self.in_the_home_of(asked).or_else(|| {
            let hostname = &self.domain.hostname;
            let passed = passed_on.relays.iter().any(|relay| relay.hostname == *hostname);
            passed.then_some(here)
        })
    }

    /// Whether its proxy said that it has the raw port on its WireGuard address. Until then another
    /// program may have it.
    fn is_opened(&self) -> bool {
        let Some(held) = &self.proxy.off_wireguard else {
            return false;
        };
        let port = (self.domain.id, self.domain.public_port);

        held.opened.as_ref().is_none_or(|opened| opened.contains(&port))
    }

    fn in_the_home_of(&self, asked: &Proxy) -> Option<Ipv4Addr> {
        lan_side(&self.proxy).filter(|_| share_a_home(asked, &self.proxy))
    }
}

/// The LAN names of other homes that the proxy beside a DNS server passes on for its own.
#[derive(Default)]
pub struct PassedOn {
    pub relays: Vec<Relay>,
    /// The domains, by id, that it can't, with the reason.
    pub left_out: Vec<(u64, String)>,
}

impl PassedOn {
    pub async fn by(proxy: &Proxy, names: &[LocalName]) -> laravel::Result<Self> {
        let mut passed_on = Self::default();
        let Some(here) = lan_side(proxy).filter(|_| proxy.dns) else {
            return Ok(passed_on);
        };
        let server = Server::find_or_fail(proxy.server_id).await?;
        let mut held_here: Option<Vec<Taken>> = None;
        // What it serves itself comes first...
        let place = |domain: &ServiceDomain| {
            let protocol = Protocol::parse(&domain.protocol).unwrap_or(Protocol::Http);
            match protocol {
                Protocol::Http => (protocol, domain.hostname.clone(), 443),
                _ => (protocol, String::new(), domain.public_port),
            }
        };
        let own = ServiceDomain::query()
            .filter(ServiceDomain::proxy_id.eq(proxy.id))
            .get()
            .await?;
        let mut taken: Vec<(Protocol, String, i64)> = own.iter().map(place).collect();
        for name in names {
            if name.domain.scope_kind() != Scope::Lan || name.in_the_home_of(proxy).is_some() {
                continue;
            }
            let place = place(&name.domain);
            if taken.contains(&place) {
                if place.0 != Protocol::Http {
                    let reason = format!("port {} is taken there", place.2);
                    passed_on.left_out.push((name.domain.id, reason));
                }
                continue;
            }
            let (Some(to), Ok(public_port)) = (name.on_wireguard(), u16::try_from(place.2)) else {
                let reason = format!("{} has no WireGuard address", name.server.name);
                passed_on.left_out.push((name.domain.id, reason));
                continue;
            };
            // Whoever is passed on would reach what holds the port, which was never opened for
            // a home network.
            if name.is_held() {
                let reason = format!(
                    "port {public_port} on {}'s WireGuard address belongs to something else",
                    name.server.name
                );
                passed_on.left_out.push((name.domain.id, reason));
                continue;
            }
            if place.0 != Protocol::Http && !name.is_opened() {
                let reason = format!("the proxy on {} hasn't opened port {public_port} yet", name.server.name);
                passed_on.left_out.push((name.domain.id, reason));
                continue;
            }
            // Traefik would open it for as long as its service is stopped, and keep that from starting.
            if place.0 != Protocol::Http {
                let held = match &mut held_here {
                    Some(held) => held,
                    unknown => unknown.insert(proxy_ports::taken_at(&server, here).await?),
                };
                if let Some(theirs) = held.iter().find(|held| held.holds(place.0, public_port)) {
                    let reason = format!("{} there has port {public_port}", theirs.by);
                    passed_on.left_out.push((name.domain.id, reason));
                    continue;
                }
            }
            passed_on.relays.push(Relay {
                id: name.domain.id,
                hostname: name.domain.hostname.clone(),
                protocol: place.0,
                public_port,
                to,
            });
            taken.push(place);
        }

        Ok(passed_on)
    }

    /// Without what the last push of `proxy` had to give up. Only for telling: the next push tries
    /// all of it again.
    pub fn as_served(mut self, proxy: &Proxy) -> Self {
        let held = proxy.off_wireguard.as_ref().map(|held| held.relays.as_slice());
        let is_held = |relay: &Relay| held.is_some_and(|held| held.contains(&relay.id));
        let (dropped, kept): (Vec<Relay>, Vec<Relay>) = self.relays.into_iter().partition(is_held);
        self.relays = kept;
        self.left_out.extend(dropped.into_iter().map(|relay| {
            let reason = format!("another program there holds port {}", relay.public_port);
            (relay.id, reason)
        }));

        self
    }
}

/// The proxies that pass web names of the one on `server` on to it, by their WireGuard address.
async fn relayed_by(server: &Server, names: &[LocalName]) -> laravel::Result<BTreeSet<Ipv4Addr>> {
    let Some(own) = server.wireguard_ip() else {
        return Ok(BTreeSet::new());
    };
    let mut addresses = BTreeSet::new();
    for other in Proxy::query().filter(Proxy::dns.eq(true)).get().await? {
        let relays = PassedOn::by(&other, names).await?.relays;
        if relays
            .iter()
            .any(|relay| relay.protocol == Protocol::Http && relay.to == own)
        {
            addresses.extend(Server::find_or_fail(other.server_id).await?.wireguard_ip());
        }
    }

    Ok(addresses)
}

/// Tells every other proxy that serves names of a home network, before or after `proxy` starts or
/// stops passing them on: each believes only those it knows of. Names those that didn't hear it.
pub async fn sync_served_through(hub: &Hub, proxy: &Proxy) -> laravel::Result<Vec<String>> {
    let mut missed = Vec::new();
    for mut other in Proxy::query()
        .filter(Proxy::id.ne(proxy.id))
        .order_by(Proxy::id.asc())
        .get()
        .await?
    {
        let serves_lan = ServiceDomain::query()
            .filter(ServiceDomain::proxy_id.eq(other.id))
            .filter(ServiceDomain::scope.eq("lan"))
            .filter(ServiceDomain::protocol.eq("http"))
            .exists()
            .await?;
        if serves_lan && let Err(error) = sync(hub, &mut other).await? {
            let server = Server::find_or_fail(other.server_id).await?;
            missed.push(format!(
                "The proxy on {} didn't hear of it, so its names may not open from every home network: {error}",
                server.name
            ));
        }
    }

    Ok(missed)
}

/// A proxy's address on the home network. Its WireGuard address isn't one, whatever was entered.
pub fn lan_side(proxy: &Proxy) -> Option<Ipv4Addr> {
    proxy.lan_ip().filter(|address| !proxy::is_wireguard(*address))
}

/// Whether devices of one home network reach both proxies. Their addresses say so, unless the owner
/// said that these are two homes with the same ones.
pub fn share_a_home(one: &Proxy, other: &Proxy) -> bool {
    let (Some(here), Some(there)) = (lan_side(one), lan_side(other)) else {
        return false;
    };

    let name = |proxy: &Proxy| proxy.home_network.as_deref().map(str::to_lowercase);

    one.id == other.id || (name(one) == name(other) && proxy::on_same_network(here, there))
}

/// Every local name on every proxy.
pub async fn local_names() -> laravel::Result<Vec<LocalName>> {
    let mut names = Vec::new();
    for proxy in Proxy::query().order_by(Proxy::id.asc()).get().await? {
        let server = Server::find_or_fail(proxy.server_id).await?;
        let domains = ServiceDomain::query()
            .with(ServiceDomain::service)
            .filter(ServiceDomain::proxy_id.eq(proxy.id))
            .filter(ServiceDomain::scope.is_in(["lan", "internal"]))
            .order_by(ServiceDomain::hostname.asc())
            .get()
            .await?;
        names.extend(domains.into_iter().map(|domain| LocalName {
            domain,
            proxy: proxy.clone(),
            server: server.clone(),
        }));
    }

    Ok(names)
}

/// What the DNS server beside `proxy` answers on each of its addresses. A name nobody on its home
/// network could open is left out there, instead of leading nowhere.
pub async fn answers_for(proxy: &Proxy) -> laravel::Result<Dns> {
    let names = local_names().await?;

    Ok(answers_with(
        proxy,
        &names,
        &PassedOn::by(proxy, &names).await?,
        LocalName::is_held,
    ))
}

fn answers_with(proxy: &Proxy, names: &[LocalName], passed_on: &PassedOn, is_held: impl Fn(&LocalName) -> bool) -> Dns {
    Dns {
        // A name with another port that is its own is answered for that one.
        wireguard: answers(names, |name| name.on_wireguard().filter(|_| !is_held(name))),
        lan: answers(names, |name| name.on_lan_of(proxy, passed_on)),
        upstreams: Vec::new(),
    }
}

/// Whether a device on a home network can open a `.lan` or `.home` name that `serving` serves. Any
/// DNS server there will do: it leads to that proxy, or its own passes the name on. A raw port that
/// is taken over there is the exception, which `/local-dns` names.
pub async fn is_on_lan(serving: &Proxy) -> laravel::Result<bool> {
    let reached_from_afar = Server::find_or_fail(serving.server_id).await?.wireguard_ip().is_some();

    Ok(Proxy::query()
        .filter(Proxy::dns.eq(true))
        .get()
        .await?
        .iter()
        .filter(|asked| lan_side(asked).is_some())
        .any(|asked| reached_from_afar || share_a_home(asked, serving)))
}

fn answers(names: &[LocalName], address: impl Fn(&LocalName) -> Option<Ipv4Addr>) -> Vec<(Ipv4Addr, String)> {
    let mut answers = Vec::new();
    for name in names {
        if let Some(address) = address(name) {
            let answer = (address, name.domain.hostname.clone());
            if !answers.contains(&answer) {
                answers.push(answer);
            }
        }
    }

    answers
}

/// The WireGuard-only names and the address serving each, which deployed containers resolve
/// without DNS.
pub async fn internal_hosts() -> laravel::Result<Vec<(Ipv4Addr, String)>> {
    Ok(answers(&local_names().await?, |name| {
        name.on_wireguard()
            .filter(|_| name.domain.hostname.ends_with(".internal"))
    }))
}

/// The hub-issued wildcard that covers a public hostname, if one was issued.
async fn covering_wildcard(hostname: &str) -> laravel::Result<Option<crate::models::Certificate>> {
    if let Some((_, parent)) = hostname.split_once('.')
        && let Some(found) = certificates::wildcard(parent).await?
    {
        return Ok(Some(found));
    }
    certificates::wildcard(hostname).await
}

/// What a domain routes to.
#[derive(Clone, Copy)]
pub enum Target<'a> {
    Service(&'a Service),
    /// Something already running that the hub doesn't manage, as the proxy's server reaches
    /// it: 127.0.0.1 for the same machine, a LAN or WireGuard address, or a name it resolves.
    Outside {
        address: &'a Upstream,
        https: bool,
    },
}

/// A domain to attach, as the person asked for it.
pub struct Attachment<'a> {
    /// Empty for the .internal name the hub gives a service.
    pub hostname: &'a str,
    pub protocol: Protocol,
    pub scope: Scope,
    /// The port the service publishes on its server, or the outside target's port.
    pub port: i64,
    /// The port in the service's container behind `port`, when it is known.
    pub container_port: Option<u16>,
    /// Raw services only; defaults to `port`.
    pub public_port: Option<i64>,
    pub srv_service: Option<&'a str>,
    pub proxied: bool,
    /// Attached by the hub itself, so the person can't remove it.
    pub managed: bool,
    /// HTTPS only, and checked already.
    pub middlewares: &'a [Pick],
    /// The Authentik that lets people in. The name answers 503 until that knows it, so what it leads
    /// to is never open.
    pub guard: Option<ReadyAuthentik>,
}

/// The only suffixes that make a name LAN-only. Fixed on purpose: everything else is an
/// internet name except `.internal`, which is WireGuard-only.
pub const LAN_SUFFIXES: [&str; 2] = ["lan", "home"];

/// LAN for `.lan` and `.home` names such as `grafana.lan`, WireGuard-only for `.internal`,
/// public for everything else. The person never picks the reach: the name says it.
pub fn scope_for(hostname: &str) -> Scope {
    let hostname = hostname.trim().trim_end_matches('.').to_ascii_lowercase();
    if hostname.ends_with(".internal") {
        Scope::Internal
    } else if LAN_SUFFIXES
        .iter()
        .any(|suffix| hostname.ends_with(&format!(".{suffix}")))
    {
        Scope::Lan
    } else {
        Scope::Public
    }
}

const HOME_ARPA: &str = "Use .lan or .home for names on the home network, or a real domain for the internet.";

/// Who a new name is for.
#[derive(Clone, Copy)]
pub enum NameFor<'a> {
    Service(&'a Service),
    /// A service that is made only once its name is free.
    NewService,
    /// Something outside the hub, reached from this proxy.
    OutsideRoute(&'a Proxy),
}

/// The name as it is kept, once it may be given away: well-formed, free, and for a service under
/// an added domain or a local ending. Only for new names. One that exists keeps working whatever
/// became of its DNS account.
pub async fn check_new_name(hostname: &str, wanted_by: NameFor<'_>) -> laravel::Result<String> {
    let hostname = hostname.trim().trim_end_matches('.').to_ascii_lowercase();
    if hostname.is_empty() {
        invalid!(hostname => "Enter a hostname.");
    }
    if !proxy::is_valid_hostname(&hostname) {
        invalid!(hostname => "Use a full hostname such as web.example.com.");
    }
    if ["containers.internal", "docker.internal"]
        .iter()
        .any(|engine| dns::holds(engine, &hostname))
    {
        invalid!(hostname => format!("{hostname} means the machine itself to Podman and Docker. Use another name."));
    }
    let mut claims = routing::claims().await?;
    claims.retain(|claim| claim.hostname == hostname);
    if let Some(holder) = other_holder(&claims, wanted_by) {
        invalid!(hostname => format!("{holder} already uses {hostname}."));
    }
    // Another port of a name it has already isn't a new name...
    if matches!(wanted_by, NameFor::OutsideRoute(_)) || !claims.is_empty() {
        return Ok(hostname);
    }
    if hostname == catalog::hub_host() {
        invalid!(hostname => "That is the hub's own address.");
    }
    let public = scope_for(&hostname) == Scope::Public;
    if public && certificates::is_local_name(&hostname) {
        invalid!(hostname => HOME_ARPA);
    }
    if public && let Some(refusal) = not_added(&hostname, wanted_by).await? {
        invalid!(hostname => refusal);
    }

    Ok(hostname)
}

/// Who else has the name, on any proxy and for any protocol: DNS answers it with one address.
fn other_holder(claims: &[Claim], wanted_by: NameFor<'_>) -> Option<String> {
    let other = |claim: &&Claim| match wanted_by {
        NameFor::Service(service) => claim.service != Some(service.uuid),
        NameFor::NewService => true,
        // One place outside may answer on several ports.
        NameFor::OutsideRoute(proxy) => claim.service.is_some() || claim.proxy_id != Some(proxy.id),
    };

    claims.iter().find(other).map(|claim| match claim.service {
        Some(_) => claim.holder.clone(),
        None => "An outside route".to_owned(),
    })
}

/// Why a name for the internet can't be used: it is under none of the added domains.
async fn not_added(hostname: &str, wanted_by: NameFor<'_>) -> laravel::Result<Option<String>> {
    let local = match wanted_by {
        // The hub gives a new service its .internal name itself.
        NameFor::NewService => "a name ending in .lan or .home",
        _ => "a name ending in .lan, .home or .internal",
    };
    let added = dns::added_domains().await?;
    if added.domains.iter().any(|domain| dns::holds(&domain.name, hostname)) {
        return Ok(None);
    }
    if let Some(silent) = added.unread.iter().find(|account| !account.remembered) {
        return Ok(Some(format!(
            "Could not check {hostname}: {}. {}",
            silent.did(),
            silent.way_out()
        )));
    }

    let names: Vec<&str> = added.domains.iter().map(|domain| domain.name.as_str()).collect();
    Ok(Some(match names[..] {
        [] => format!("No domain is added yet. Connect its DNS account under Public DNS in Network, or use {local}."),
        [_, _, _, _, ..] => format!(
            "{hostname} is not under a domain you added. Use {} or another of them, or {local}.",
            names[..3].join(", ")
        ),
        _ => format!(
            "{hostname} is not under a domain you added. Use {}, or {local}.",
            names.join(", ")
        ),
    }))
}

/// Refuses a name `proxy` can't serve. `attach` asks it, and so does whoever has to know before
/// making what the name will point at.
pub async fn check_name(proxy: &Proxy, hostname: &str, protocol: Protocol, scope: Scope) -> laravel::Result<()> {
    if scope == Scope::Internal && protocol == Protocol::Udp {
        invalid!(protocol => "An .internal name can't carry UDP: the proxy can't filter UDP by sender, so the LAN could reach it too. Use TCP or HTTP.");
    }
    if !proxy::is_valid_hostname(hostname) {
        invalid!(hostname => "Use a full hostname such as web.example.com.");
    }
    match scope {
        Scope::Public if certificates::is_local_name(hostname) => {
            invalid!(hostname => HOME_ARPA);
        }
        Scope::Lan
            if !LAN_SUFFIXES
                .iter()
                .any(|suffix| hostname.ends_with(&format!(".{suffix}"))) =>
        {
            invalid!(hostname => "LAN names end in .lan or .home, such as mail.lan.");
        }
        Scope::Lan if lan_side(proxy).is_none() && !Proxy::query().filter(Proxy::dns.eq(true)).exists().await? => {
            invalid!(hostname => "Nothing would answer this name: no DNS server of the hub is on. Turn one on under Local DNS in Network.");
        }
        _ => {}
    }
    if protocol == Protocol::Http {
        check_unserved(proxy, hostname, protocol, 443).await?;
    }

    Ok(())
}

/// Refuses what `proxy` serves already: a name on HTTPS, or a raw port under any name.
async fn check_unserved(proxy: &Proxy, hostname: &str, protocol: Protocol, public_port: i64) -> laravel::Result<()> {
    let routes = ServiceDomain::query()
        .filter(ServiceDomain::proxy_id.eq(proxy.id))
        .filter(ServiceDomain::protocol.eq(protocol.slug()));
    if protocol == Protocol::Http {
        if routes.filter(ServiceDomain::hostname.eq(hostname)).exists().await? {
            invalid!(hostname => format!("{hostname} already answers on HTTPS."));
        }
    } else if has_route_on(proxy, protocol, public_port).await? {
        invalid!(public_port => PORT_SERVED);
    }

    Ok(())
}

const PORT_SERVED: &str = "This proxy already uses that port.";

async fn has_route_on(proxy: &Proxy, protocol: Protocol, public_port: i64) -> laravel::Result<bool> {
    ServiceDomain::query()
        .filter(ServiceDomain::proxy_id.eq(proxy.id))
        .filter(ServiceDomain::protocol.eq(protocol.slug()))
        .filter(ServiceDomain::public_port.eq(public_port))
        .exists()
        .await
}

/// Why a service can't have a domain where it is.
pub const OFF_THE_NETWORK: &str = "Domains need the service on a machine in the WireGuard network. For this machine, use Add this machine on the Servers page and connect it.";

/// Held from the last look at who has a name or the port it leads to until it is written down, so two
/// forms sent at once can't both get it. Only the web server gives out names somebody typed.
static NAMING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Records the domain, creates its DNS records where a connected zone holds it and pushes the
/// proxy's routes. Returns what happened, one line each, and whether any of it failed.
pub async fn attach(
    hub: &Hub,
    target: Target<'_>,
    proxy: Proxy,
    route: Attachment<'_>,
) -> laravel::Result<(String, bool)> {
    let scope = route.scope;
    let hostname = match target {
        Target::Service(service) => {
            if upstream(service).await?.is_none() {
                invalid!(hostname => OFF_THE_NETWORK);
            }
            let hostname = route.hostname.trim().trim_end_matches('.').to_ascii_lowercase();
            if scope == Scope::Internal && hostname.is_empty() {
                internal_host(service).await?
            } else {
                let own = Service::find_or_fail(service.id).await?.internal_host.as_deref() == Some(&*hostname);
                if scope == Scope::Internal && !own && internal_name_taken(&hostname, Some(proxy.id)).await? {
                    invalid!(hostname => "Another service or proxy already uses that .internal name.");
                }
                hostname
            }
        }
        Target::Outside { .. } => {
            let hostname = route.hostname.trim().trim_end_matches('.').to_ascii_lowercase();
            if scope == Scope::Internal && internal_name_taken(&hostname, Some(proxy.id)).await? {
                invalid!(hostname => "A hub service or another proxy already uses that .internal name.");
            }
            hostname
        }
    };
    check_name(&proxy, &hostname, route.protocol, scope).await?;
    let protocol = route.protocol;
    let public_port = match protocol {
        Protocol::Http => 443,
        _ => route.public_port.unwrap_or(route.port),
    };

    let proxy_server = Server::find_or_fail(proxy.server_id).await?;
    if protocol != Protocol::Http {
        let (service, upstream) = match &target {
            Target::Service(service) => (Some(*service), upstream(service).await?.map(Upstream::from)),
            Target::Outside { address, .. } => (None, Some(Upstream::clone(address))),
        };
        let route = raw_route_to(upstream, protocol, scope, route.port, public_port);
        check_public_port(hub, &proxy, &proxy_server, route, service).await?;
    }

    let (service_id, target_host, target_https) = match target {
        Target::Service(service) => (Some(service.id), None, false),
        Target::Outside { address, https } => (None, Some(address.host()), https && protocol == Protocol::Http),
    };
    let public = scope == Scope::Public;
    let zone = if public {
        dns::find_zone(&hostname).await?
    } else {
        Ok(None)
    };
    // Only Cloudflare can stand in front of a name, and only one whose record the hub makes there.
    let on_cloudflare = matches!(&zone, Ok(Some((account, _))) if account.provider_kind() == ProviderKind::Cloudflare);
    // Asked last: a removal looks for new names once more before it ends.
    if let Some(refusal) = why_closed(&[proxy.id]).await? {
        invalid!(hostname => format!("{hostname} was not added: {refusal}"));
    }
    let guard = route.guard.filter(|_| protocol == Protocol::Http);
    // Looking up its zone and its port takes long enough for somebody else to get the name.
    let naming = NAMING.lock().await;
    let mut claims = routing::claims().await?;
    claims.retain(|claim| claim.hostname == hostname);
    let wanted_by = match target {
        Target::Service(service) => NameFor::Service(service),
        Target::Outside { .. } => NameFor::OutsideRoute(&proxy),
    };
    if let Some(holder) = other_holder(&claims, wanted_by) {
        invalid!(hostname => format!("{holder} already uses {hostname}."));
    }
    check_unserved(&proxy, &hostname, protocol, public_port).await?;
    // The hub's own name follows what its service has already.
    if let Target::Service(service) = target
        && !route.managed
    {
        Box::pin(check_service_port(service, route.port, protocol, None)).await?;
    }
    // In one step with what decides who gets in: another push of this proxy may read the name before
    // this one does.
    let domain = db::transaction(async |_| {
        let domain = create!(ServiceDomain {
            service_id: service_id,
            target_host: target_host,
            target_https: target_https,
            proxy: &proxy,
            hostname: &hostname,
            protocol: protocol.slug(),
            scope: scope.slug(),
            port: route.port,
            container_port: route.container_port.map(i64::from),
            public_port,
            srv_service: route
                .srv_service
                .filter(|s| public && !s.is_empty() && protocol != Protocol::Http),
            proxied: on_cloudflare && route.proxied && protocol == Protocol::Http,
            managed: route.managed && scope == Scope::Internal,
            guarded: guard.is_some(),
            authentik_id: guard.as_ref().map(|authentik| authentik.id),
            guard_slug: guard.as_ref().map(|_| authentik::guard_slug(&hostname)),
            open_until: None::<Timestamp>,
        })
        .await?;
        if protocol == Protocol::Http {
            middlewares::write(domain.id, route.middlewares).await?;
        }
        Ok(domain)
    })
    .await?;
    drop(naming);

    let mut report = Vec::new();
    let mut failed = false;
    if public {
        match publish_dns(&domain, &proxy_server, &zone).await? {
            Ok(Some(records)) => report.push(format!("DNS: created {records}.")),
            Ok(None) => report.push(format!(
                "No connected DNS zone holds {hostname}; point it at {} yourself.",
                public_address(&proxy_server).unwrap_or_else(|| proxy_server.host.clone())
            )),
            Err(error) => {
                failed = true;
                report.push(format!("DNS: {error}"));
            }
        }
        if zone.is_err() && route.proxied && protocol == Protocol::Http {
            report.push("Cloudflare stays off until then: turn it on in the same place.".into());
        }
    }
    match sync_affected(hub, proxy.id).await? {
        Ok(synced) => {
            report.push(format!("{} now routes {hostname}.", proxy_server.name));
            if !public {
                failed |= !synced.missed.is_empty();
                report.extend(synced.missed);
            }
        }
        Err(error) => {
            failed = true;
            report.push(format!(
                "Added {hostname}, but the proxy on {} could not be updated: {error}\nOnce that is fixed, press Push config under Proxies in Network.",
                proxy_server.name
            ));
        }
    }
    if let Ok(Some(zone)) = zone
        && protocol == Protocol::Http
        && request_wildcard(hub, &hostname, zone).await?
    {
        report
            .push("Asking Let's Encrypt for a wildcard certificate; it replaces the per-name one in a minute.".into());
    }
    if public && protocol != Protocol::Http {
        report.push(open_firewall(protocol, public_port, &proxy_server));
    }
    if let Some(authentik) = guard {
        report.push(format!(
            "Setting up its sign-in. It answers 503 until {} knows the name, usually within 20 seconds.",
            authentik.name
        ));
        let (hub, domain) = (Hub::clone(hub), domain.clone());
        task::background(async move { Box::pin(guards::set_up(&hub, &domain, &authentik)).await.map(drop) })?;
    }

    Ok((report.join("\n"), failed))
}

/// Refuses a service port that somebody else got since the form was checked. For whoever holds `NAMING`.
async fn check_service_port(
    service: &Service,
    port: i64,
    protocol: Protocol,
    edited: Option<&ServiceDomain>,
) -> laravel::Result<()> {
    let port = u16::try_from(port).unwrap_or_default();
    let found = Box::pin(proxy_ports::finding_for_name(service, port, protocol, edited)).await?;
    if let Some(finding) = found.filter(Finding::is_error) {
        invalid!(port => finding.message);
    }

    Ok(())
}

fn open_firewall(protocol: Protocol, public_port: i64, proxy_server: &Server) -> String {
    format!(
        "Open {} port {public_port} in {}'s cloud firewall if it has one.",
        protocol.slug().to_uppercase(),
        proxy_server.name
    )
}

/// What can change about a domain while it goes on answering. Another name or protocol is another
/// domain: it is added next to this one, which is then removed.
pub struct Change {
    pub proxy: Proxy,
    /// Where an outside route leads; nothing for a service's domain.
    pub outside: Option<(Upstream, bool)>,
    pub port: i64,
    pub container_port: Option<u16>,
    /// Raw domains only; defaults to `port`.
    pub public_port: Option<i64>,
    pub srv_service: Option<String>,
    pub proxied: bool,
    /// Checked already; `None` leaves them as they are.
    pub middlewares: Option<Vec<Pick>>,
}

/// What came of a change.
#[derive(Debug)]
pub struct Changed {
    /// What happened, one line each.
    pub report: String,
    /// Whether any of it failed.
    pub failed: bool,
    /// Without it nothing was changed, and the report says why.
    pub saved: bool,
}

impl Changed {
    fn refused(report: String) -> Self {
        Self {
            report,
            failed: true,
            saved: false,
        }
    }
}

/// Changes a domain in place. One that moves to another proxy is served there before its DNS
/// follows, and only then taken off the old one; if the new one or the DNS doesn't take it, it
/// stays where it was. Returns what happened like `attach`, or `None` when nothing is different.
pub async fn change(hub: &Hub, domain: ServiceDomain, to: Change) -> laravel::Result<Option<Changed>> {
    let hub = hub.clone();

    // A task of its own, so someone leaving the page doesn't leave it halfway between two proxies.
    task::spawn(async move { Box::pin(change_now(&hub, domain, to, OldProxy::GoesOn)).await }).await?
}

/// `change` for a domain whose proxy is about to be stopped or is gone: that one isn't told, and
/// its other names follow.
pub async fn hand_over(hub: &Hub, domain: ServiceDomain, to: Change) -> laravel::Result<Option<Changed>> {
    let hub = hub.clone();

    task::spawn(async move { Box::pin(change_now(&hub, domain, to, OldProxy::Leaves)).await }).await?
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OldProxy {
    GoesOn,
    Leaves,
}

async fn change_now(
    hub: &Hub,
    mut domain: ServiceDomain,
    to: Change,
    old: OldProxy,
) -> laravel::Result<Option<Changed>> {
    let before = domain.clone();
    let protocol = Protocol::parse(&domain.protocol).unwrap_or(Protocol::Http);
    let scope = domain.scope_kind();
    let public = scope == Scope::Public;
    let raw = protocol != Protocol::Http;
    let moves = to.proxy.id != before.proxy_id;
    let public_port = if raw { to.public_port.unwrap_or(to.port) } else { 443 };
    let server = Server::find_or_fail(to.proxy.server_id).await?;
    if old == OldProxy::GoesOn
        && let Some(refusal) = why_closed(&[before.proxy_id, to.proxy.id]).await?
    {
        return Ok(Some(Changed::refused(format!("Nothing was changed: {refusal}"))));
    }

    // The proxy that serves it has checked its name already, and holds its port itself.
    if moves {
        let others = ServiceDomain::query()
            .filter(ServiceDomain::hostname.eq(domain.hostname.as_str()))
            .filter(ServiceDomain::id.ne(domain.id))
            .filter(ServiceDomain::proxy_id.ne(to.proxy.id));
        check_name(&to.proxy, &domain.hostname, protocol, scope).await?;
        if old == OldProxy::GoesOn && others.exists().await? {
            invalid!(proxy => "This name has more routes on its proxy, and one name can't lead to two proxies.");
        }
    }
    if raw && (moves || public_port != before.public_port) {
        let service = match domain.service_id {
            Some(id) => Some(Service::find_or_fail(id).await?),
            None => None,
        };
        let upstream = match (&service, &to.outside) {
            (Some(service), _) => upstream(service).await?.map(Upstream::from),
            (None, Some((address, _))) => Some(address.clone()),
            (None, None) => domain.target_host.as_deref().and_then(Upstream::parse),
        };
        let route = raw_route_to(upstream, protocol, scope, to.port, public_port);
        check_public_port(hub, &to.proxy, &server, route, service.as_ref()).await?;
    }

    domain.proxy_id = to.proxy.id;
    domain.port = to.port;
    domain.container_port = to.container_port.map(i64::from);
    domain.public_port = public_port;
    domain.srv_service = to.srv_service.filter(|name| public && raw && !name.is_empty());
    domain.proxied = public && !raw && to.proxied;
    // One the hub couldn't make when the name was added is made now. A proxy that leaves moves what
    // is there and no more.
    let lacking = if public && old == OldProxy::GoesOn && !keeps_records(&before).await? {
        Some(dns::zone_without(&before.hostname).await?)
    } else {
        None
    };
    if domain.proxied && !before.proxied {
        match &lacking {
            Some(Ok(None)) => {
                invalid!(proxied => "You keep this name's DNS record yourself: change it at Cloudflare.");
            }
            Some(Err(silent)) => {
                invalid!(proxied => format!("{}, so Cloudflare can't be set now. {}", silent.did(), silent.way_out()));
            }
            _ => {}
        }
    }
    let lacking = lacking.and_then(Result::ok).flatten();
    if let Some((address, https)) = to.outside {
        domain.target_host = Some(address.host());
        domain.target_https = https && !raw;
    }
    let rules_before = middlewares::of(domain.id).await?;
    let same = |rules: &Vec<Pick>| rules.len() == rules_before.len() && rules.iter().all(|r| rules_before.contains(r));
    // Only new ones are written: what somebody else puts there meanwhile stays.
    let rules = to.middlewares.filter(|rules| !raw && !same(rules));
    let before_that = rules.as_ref().map(|_| rules_before.as_slice());
    let settings = |domain: &ServiceDomain| {
        (
            (domain.proxy_id, domain.port, domain.public_port),
            (domain.srv_service.clone(), domain.proxied),
            (domain.target_host.clone(), domain.target_https),
        )
    };
    // Saved before, but the proxy didn't take it: saving it again sends it again.
    let rules_wait = !middlewares::are_taken(&to.proxy, &before, &rules_before);
    let is_missed = !moves && (rules_wait || to.proxy.status == "failed");
    if settings(&domain) == settings(&before) && rules.is_none() && lacking.is_none() && !is_missed {
        // The proxy never learns of the container's port...
        if domain.container_port != before.container_port {
            write(&domain).await?;
            if let (Some(_), Some(port)) = (before.container_port, domain.container_port) {
                return Ok(Some(Changed {
                    report: format!("{} leads to {}:{port}.", domain.hostname, domain.port),
                    failed: false,
                    saved: true,
                }));
            }
        }
        return Ok(None);
    }
    let dns_differs = public
        && (moves
            || domain.proxied != before.proxied
            || domain.srv_service != before.srv_service
            || (domain.srv_service.is_some() && public_port != before.public_port));
    let hostname = &before.hostname;
    let refused = |error: String| format!("Nothing was changed: {hostname} stays as it was.\n{error}");
    let makes_record = lacking.is_some();
    let zone = match lacking {
        Some(found) => Ok(Some(found)),
        None if dns_differs => kept_zone(&before).await?,
        None => Ok(None),
    };
    let zone = match zone {
        Ok(zone) => zone,
        Err(error) => return Ok(Some(Changed::refused(refused(format!("DNS: {error}"))))),
    };
    // What only DNS knows is written down once it took it: a hub that stops before that sends it when
    // the form is saved again.
    let mut told = domain.clone();
    if !moves && zone.is_some() {
        told.proxied = before.proxied;
        told.srv_service.clone_from(&before.srv_service);
    }
    let naming = NAMING.lock().await;
    if let Some(id) = domain.service_id.filter(|_| domain.port != before.port) {
        let service = Service::find_or_fail(id).await?;
        Box::pin(check_service_port(&service, domain.port, protocol, Some(&before))).await?;
    }
    write_with(&told, rules.as_deref()).await?;
    drop(naming);

    let (mut report, mut failed, mut keeps_port) = (Vec::new(), false, false);
    if moves {
        let mut proxy = to.proxy;
        if let Err(error) = sync_alone(hub, &mut proxy).await? {
            write_with(&before, before_that).await?;
            return Ok(Some(Changed::refused(refused(format!(
                "The proxy on {}: {error}",
                server.name
            )))));
        }
        if let Some(zone) = &zone
            && let Err(error) = repoint_dns(&domain, &server, zone).await?
        {
            write_with(&before, before_that).await?;
            let old_server = Server::find_or_fail(Proxy::find_or_fail(before.proxy_id).await?.server_id).await?;
            let _ = repoint_dns(&before, &old_server, zone).await?;
            let _ = sync_affected(hub, proxy.id).await?;
            return Ok(Some(Changed::refused(refused(format!("DNS: {error}")))));
        }
        report.push(format!("{} now routes {hostname}.", server.name));
        if makes_record {
            report.push(format!("DNS: created the record for {hostname}."));
        }
        let left = match old {
            // The DNS servers lead to the new place before the old one drops the name.
            OldProxy::GoesOn => {
                let missed = sync_dns_servers(hub, Some(before.proxy_id)).await?.missed;
                match Proxy::find(before.proxy_id).await? {
                    Some(mut old) => sync(hub, &mut old).await?.map(|output| Synced { output, missed }),
                    None => Ok(Synced::default()),
                }
            }
            OldProxy::Leaves => Ok(Synced::default()),
        };
        match left {
            Ok(synced) if !public => {
                failed |= !synced.missed.is_empty();
                report.extend(synced.missed);
            }
            Ok(_) => {}
            Err(error) => {
                failed = true;
                report.push(format!(
                    "The proxy it left didn't update and may still serve it: {error}"
                ));
            }
        }
    } else {
        let as_set = format!("{} routes {hostname} as you set it.", server.name);
        match sync_affected(hub, before.proxy_id).await? {
            Ok(synced) => {
                report.push(as_set.clone());
                if !public {
                    failed |= !synced.missed.is_empty();
                    report.extend(synced.missed);
                }
            }
            Err(error) => {
                failed = true;
                let asks_now =
                    !before.is_guarded() && rules.as_deref().unwrap_or(&rules_before).iter().any(Pick::is_access);
                let asked_before = rules_before.iter().any(Pick::is_access);
                // `guards::reopen` does, for what stands in front of a name.
                let again = if rules.is_some() || rules_wait {
                    " The hub tries again every minute."
                } else {
                    ""
                };
                report.push(match (asks_now, asked_before) {
                    (true, false) => {
                        format!("Saved, but the proxy didn't take it: anyone can still reach it.{again}\n{error}")
                    }
                    (true, true) if rules_wait => {
                        format!("Saved, but the proxy didn't take it: anyone may still reach it.{again}\n{error}")
                    }
                    _ => format!("Saved, but the proxy didn't take it.{again}\n{error}"),
                });
            }
        }
        if let Some(zone) = &zone {
            match repoint_dns(&domain, &server, zone).await? {
                Ok(()) => {
                    write_what_dns_took(&told, &domain).await?;
                    if makes_record {
                        report.push(format!("DNS: created the record for {hostname}."));
                    }
                }
                Err(error) => {
                    failed = true;
                    report.push(format!("DNS: {error}"));
                    // The record goes on naming the port it had, so that one is served again.
                    if !makes_record && told.srv_service.is_some() && public_port != before.public_port {
                        keeps_port = true;
                        report.retain(|line| *line != as_set);
                        // Somebody may have picked another one meanwhile.
                        let row = ServiceDomain::query()
                            .filter(ServiceDomain::id.eq(domain.id))
                            .filter(ServiceDomain::proxy_id.eq(before.proxy_id))
                            .filter(ServiceDomain::public_port.eq(public_port));
                        let taken_back = update!(row {
                            public_port: before.public_port
                        })
                        .await?;
                        if taken_back > 0 {
                            report.push(format!(
                                "It stays on port {} until DNS takes the new one.",
                                before.public_port
                            ));
                        }
                        if let Err(error) = sync_affected(hub, before.proxy_id).await? {
                            report.push(format!("The proxy didn't take that back yet: {error}"));
                        }
                    }
                }
            }
        }
    }
    if public && moves && zone.is_none() {
        report.push(format!(
            "The hub doesn't keep its DNS records; point it at {} yourself.",
            public_address(&server).unwrap_or_else(|| server.host.clone())
        ));
    }
    if public && raw && !keeps_port && (moves || public_port != before.public_port) {
        report.push(open_firewall(protocol, public_port, &server));
    }

    Ok(Some(Changed {
        report: report.join("\n"),
        failed,
        saved: true,
    }))
}

/// `write`, in one step with what stands in front of the domain: no push may read one without the
/// other.
async fn write_with(domain: &ServiceDomain, rules: Option<&[Pick]>) -> laravel::Result<()> {
    db::transaction(async |_| {
        write(domain).await?;
        match rules {
            Some(rules) => middlewares::write(domain.id, rules).await,
            None => Ok(()),
        }
    })
    .await
}

/// Saves what `change` may touch and nothing else: a guard may be set up meanwhile.
async fn write(domain: &ServiceDomain) -> laravel::Result<()> {
    let row = ServiceDomain::query().filter(ServiceDomain::id.eq(domain.id));

    update!(row {
        proxy_id: domain.proxy_id,
        port: domain.port,
        container_port: domain.container_port,
        public_port: domain.public_port,
        srv_service: domain.srv_service.clone(),
        proxied: domain.proxied,
        target_host: domain.target_host.clone(),
        target_https: domain.target_https,
    })
    .await
    .map(drop)
}

/// Saves what waited for DNS, where the row still says what this request `told` it: by now another one
/// may have changed the domain, also its port or its proxy.
async fn write_what_dns_took(told: &ServiceDomain, domain: &ServiceDomain) -> laravel::Result<()> {
    let row = || ServiceDomain::query().filter(ServiceDomain::id.eq(domain.id));

    if domain.proxied != told.proxied {
        let row = row().filter(ServiceDomain::proxied.eq(told.proxied));
        update!(row {
            proxied: domain.proxied
        })
        .await?;
    }
    if domain.srv_service != told.srv_service {
        let row = match told.srv_service.as_deref() {
            Some(name) => row().filter(ServiceDomain::srv_service.eq(name)),
            None => row().filter(ServiceDomain::srv_service.is_null()),
        };
        update!(row {
            srv_service: domain.srv_service.clone()
        })
        .await?;
    }

    Ok(())
}

/// A raw route that isn't saved yet, for what has to be known before that.
pub fn raw_route_to(
    upstream: Option<Upstream>,
    protocol: Protocol,
    scope: Scope,
    port: i64,
    public_port: i64,
) -> Route {
    Route {
        id: 0,
        hostname: String::new(),
        protocol,
        scope,
        upstream: upstream.unwrap_or_else(|| Ipv4Addr::LOCALHOST.into()),
        port: u16::try_from(port).unwrap_or_default(),
        public_port: u16::try_from(public_port).unwrap_or_default(),
        hub_certificate: false,
        upstream_https: false,
        sign_in: None,
        middlewares: Vec::new(),
        closed: false,
    }
}

/// What is against `proxy` answering on a new address in its home network: its DNS server and its raw LAN
/// names come along, and a service may have one of their ports there, also one that is stopped.
pub async fn against_lan_address(proxy: &Proxy, address: Ipv4Addr) -> laravel::Result<Option<String>> {
    let server = Server::find_or_fail(proxy.server_id).await?;
    if proxy.dns
        && let Some(finding) = Box::pin(proxy_ports::finding_for_dns(&server, [address])).await?
    {
        return Ok(Some(finding.message));
    }

    let there = [Bind::Address(address)];
    let raw = ServiceDomain::query()
        .filter(ServiceDomain::proxy_id.eq(proxy.id))
        .filter(ServiceDomain::protocol.ne("http"))
        .filter(ServiceDomain::scope.eq("lan"))
        .order_by(ServiceDomain::id.asc())
        .get()
        .await?;
    for domain in raw {
        let (Some(protocol), Ok(port)) = (Protocol::parse(&domain.protocol), u16::try_from(domain.public_port)) else {
            continue;
        };
        let service = match domain.service_id {
            Some(id) => Service::find(id).await?,
            None => None,
        };
        let listener = Listener::Proxy(service.as_ref());
        let found = Box::pin(proxy_ports::finding_for_listener(
            &server, listener, protocol, port, &there,
        ))
        .await?;
        if let Some(finding) = found.filter(Finding::is_error) {
            let hostname = &domain.hostname;
            return Ok(Some(format!(
                "{} The proxy needs it there for {hostname}.",
                finding.message
            )));
        }
    }

    Ok(None)
}

/// What the hub itself knows against `proxy` opening the public port of a raw route: ports it never
/// opens, its other routes, and what services, databases and the hub have on its machine. `service` is
/// the one the route leads to.
pub async fn against_public_port(
    proxy: &Proxy,
    server: &Server,
    route: &Route,
    service: Option<&Service>,
) -> laravel::Result<Option<Finding>> {
    let port = route.public_port;
    let refused = |message: &str| Ok(Some(Finding::alone(Severity::Error, port, message)));
    if proxy::RESERVED_PORTS.contains(&port) {
        return refused("Pick a port other than 22, 53, 80, 443 and 51820.");
    }
    if has_route_on(proxy, route.protocol, i64::from(port)).await? {
        return refused(PORT_SERVED);
    }

    // A LAN name does without the WireGuard address where a service has its port there, unless it has
    // no other. A service that answers on that very port itself needs no proxy, so nothing is opened.
    let binds = opened_on(proxy, server).bind_addresses(route);
    let needed = &binds[..binds.len().min(1)];

    proxy_ports::finding_for_listener(server, Listener::Proxy(service), route.protocol, port, needed).await
}

/// The proxy with nothing but its addresses, which decide where a route of it listens.
fn opened_on(proxy: &Proxy, server: &Server) -> proxy::Proxy {
    proxy::Proxy {
        wg_address: server.wireguard_ip(),
        lan_address: proxy.lan_ip(),
        ..proxy::Proxy::default()
    }
}

/// Refuses a raw port that `proxy` can't open.
async fn check_public_port(
    hub: &Hub,
    proxy: &Proxy,
    server: &Server,
    route: Route,
    service: Option<&Service>,
) -> laravel::Result<()> {
    let found = Box::pin(against_public_port(proxy, server, &route, service)).await?;
    if let Some(finding) = found.filter(Finding::is_error) {
        invalid!(public_port => finding.message);
    }

    ensure_port_free(hub, proxy, server, route).await
}

/// Refuses a raw port another program on the proxy's server already holds, such as a mail
/// server's own 25, or where proxies ask an Authentik that may be down right now. Makes sure the
/// root helper lets the proxy bind ports below 80. When the server can't be asked, what listens
/// there is left to the next push, which refuses it too.
async fn ensure_port_free(hub: &Hub, proxy: &Proxy, server: &Server, route: Route) -> laravel::Result<()> {
    let port = route.public_port;
    let mut probe = proxy::Proxy {
        routes: vec![route],
        ..opened_on(proxy, server)
    };
    if let Some((id, refusal)) = guards::refused_routes(&probe).await?.pop()
        && !probe.keep_off_wireguard(id)
    {
        invalid!(public_port => refusal);
    }

    let ssh = server.ssh(hub);
    let Ok(listeners) = proxy::listening(&ssh).await else {
        return Ok(());
    };
    // A LAN port may have to do without the WireGuard address, as when it is pushed...
    if probe.bind_addresses(&probe.routes[0]).len() > 1 {
        probe.yield_to(&listeners);
    }
    if let Some(held) = probe.conflicts(&listeners).into_iter().find(|c| c.port == port) {
        invalid!(public_port => format!("{} already uses {held}. Route a domain to it instead, or pick another port.", server.name));
    }

    if port < 80 && !hub_ops::wireguard::helper_binds_low_ports(&ssh).await {
        match hub_ops::wireguard::install(&ssh).await {
            Ok(hub_ops::wireguard::Install::Installed(_)) => {}
            Ok(hub_ops::wireguard::Install::NeedsRoot { command, .. }) => {
                invalid!(public_port => format!("Ports below 80 need root once on {}. Run:\n{command}\nThen try again.", server.name));
            }
            Err(error) => invalid!(public_port => error.to_string()),
        }
    }

    Ok(())
}

/// Starts issuing the wildcard that covers a hostname in its zone, unless a fresh one
/// exists. The proxies serving names under it are synced once it arrives.
async fn request_wildcard(hub: &Hub, hostname: &str, (provider, zone): (DnsProvider, Zone)) -> laravel::Result<bool> {
    if hub.acme_directory.is_empty() {
        return Ok(false);
    }
    let base = certificates::wildcard_base(hostname, &zone.name);
    if certificates::wildcard(&base).await?.is_some_and(|c| c.is_fresh()) {
        return Ok(false);
    }

    let hub = Hub::clone(hub);
    task::background(async move {
        if let Ok(Ok(())) = certificates::issue_wildcard(&hub.acme_directory, &provider, &zone, &base).await {
            resync_public(&hub).await?;
        }
        Ok(())
    })?;

    Ok(true)
}

/// Renews the wildcards that are due and the local certificates near expiry, then syncs every
/// proxy so they serve the new ones. Wildcards nothing uses any more are dropped.
pub async fn renew_certificates(hub: &Hub) -> laravel::Result<()> {
    let mut changed = false;
    for certificate in crate::models::Certificate::query()
        .filter(crate::models::Certificate::kind.eq("wildcard"))
        .get()
        .await?
    {
        let base = certificate.name.trim_start_matches("*.").to_owned();
        let used = ServiceDomain::query()
            .filter(ServiceDomain::scope.eq("public"))
            .get()
            .await?
            .iter()
            .any(|d| d.hostname == base || d.hostname.split_once('.').is_some_and(|(_, parent)| parent == base));
        if !used {
            certificate.delete().await?;
            changed = true;
            continue;
        }
        if certificate.is_fresh() || hub.acme_directory.is_empty() {
            continue;
        }
        if let Ok(Some((provider, zone))) = dns::find_zone(&base).await? {
            changed |= matches!(
                certificates::issue_wildcard(&hub.acme_directory, &provider, &zone, &base).await?,
                Ok(())
            );
        }
    }

    certificates::forget_orphans().await?;
    let local_due = crate::models::Certificate::query()
        .filter(crate::models::Certificate::kind.eq("local"))
        .get()
        .await?
        .iter()
        .any(|c| !c.is_fresh());
    if changed || local_due {
        resync_public(hub).await?;
    }

    Ok(())
}

async fn resync_public(hub: &Hub) -> laravel::Result<()> {
    for mut proxy in Proxy::query().get().await? {
        let _ = sync(hub, &mut proxy).await?;
    }

    Ok(())
}

/// The service's WireGuard-only name, `<project>-<service>-<hash>.internal`. Chosen the first
/// time it's needed and stored, so renaming the project or service never changes it.
pub async fn internal_host(service: &Service) -> laravel::Result<String> {
    let mut service = Service::find_or_fail(service.id).await?;
    if let Some(host) = &service.internal_host {
        return Ok(host.clone());
    }
    let project = Project::find_or_fail(service.project_id).await?;
    let host = loop {
        let candidate = internal_name(&project.name, &service.name, &hub_ops::hex(3));
        if !internal_name_taken(&candidate, None).await? {
            break candidate;
        }
    };
    update!(service {
        internal_host: Some(host.clone())
    })
    .await?;

    Ok(host)
}

/// Every DNS proxy answers every `.internal` name, so one name may only point one way: at a
/// service, or at routes on a single proxy (`except`, which may hold it for several ports).
async fn internal_name_taken(hostname: &str, except: Option<u64>) -> laravel::Result<bool> {
    let mut routes = ServiceDomain::query().filter(ServiceDomain::hostname.eq(hostname));
    if let Some(proxy_id) = except {
        routes = routes.filter(ServiceDomain::proxy_id.ne(proxy_id));
    }

    Ok(Service::query()
        .filter(Service::internal_host.eq(hostname))
        .exists()
        .await?
        || routes.exists().await?)
}

pub fn internal_name(project: &str, service: &str, hash: &str) -> String {
    let slug = |name: &str| -> String {
        let slug: String = name
            .to_ascii_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        let slug = slug
            .split('-')
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("-");
        let slug: String = slug.chars().take(26).collect();
        let slug = slug.trim_end_matches('-');
        if slug.is_empty() {
            "app".to_owned()
        } else {
            slug.to_owned()
        }
    };

    format!("{}-{}-{hash}.internal", slug(project), slug(service))
}

/// Gives a freshly deployed service its WireGuard-only HTTPS name on the first port it
/// publishes, served by the proxy on its own machine or else the gateway's. Does nothing when
/// it already has one, publishes nothing, or no proxy is in reach. Another .internal name somebody
/// chose for it doesn't count, nor its own one on a raw port: links between the hub's own parts need this one.
pub async fn ensure_internal(hub: &Hub, service: &Service) -> laravel::Result<Option<String>> {
    // Only the proxy beside an outpost talks to it, without any name.
    if Outpost::find_for(service).await?.is_some() {
        return Ok(None);
    }
    if upstream(service).await?.is_none() {
        return Ok(None);
    }
    let hostname = internal_host(service).await?;
    if ServiceDomain::query()
        .filter(ServiceDomain::service_id.eq(service.id))
        .filter(ServiceDomain::hostname.eq(hostname.as_str()))
        .filter(ServiceDomain::protocol.eq("http"))
        .exists()
        .await?
    {
        return Ok(None);
    }
    let published = port_pairs::for_browsers(port_pairs::published_by(service).await?.unwrap_or_default());
    let Some((port, container_port)) = port_pairs::first_web_port(&published) else {
        return Ok(None);
    };
    let Ok(proxy) = routing::proxy_for(service.server_id, Some(service), &hostname, Scope::Internal).await? else {
        return Ok(None);
    };

    let route = Attachment {
        hostname: "",
        protocol: Protocol::Http,
        scope: Scope::Internal,
        port: i64::from(port),
        container_port: Some(container_port),
        public_port: None,
        srv_service: None,
        proxied: false,
        managed: true,
        middlewares: &[],
        guard: None,
    };
    let (report, _) = attach(hub, Target::Service(service), proxy, route).await?;

    Ok(Some(report))
}

/// Leads the service's own WireGuard name to the port it publishes now, once a deploy took the one it led
/// to out of the file: whoever gets that port next would answer under the name. Goes by what was deployed,
/// not by what is saved. A name that somebody added is theirs to change. One that has nowhere to go stays,
/// because it may have a sign-in that a new one would come without, and the log says so.
pub async fn follow_ports(hub: &Hub, service: &Service, deployed: &Deployment) -> laravel::Result<Option<String>> {
    let Some(compose) = &deployed.compose else {
        return Ok(None);
    };
    let managed = ServiceDomain::query()
        .filter(ServiceDomain::service_id.eq(service.id))
        .filter(ServiceDomain::managed.eq(true))
        .filter(ServiceDomain::protocol.eq("http"));
    let Some(domain) = managed.first().await? else {
        return Ok(None);
    };
    let links = databases::links(service).await?;
    let reached = upstream(service).await?;
    let published_by = |deployment: &Deployment, compose: &str| {
        let env = deployment.env.as_deref().map(String::as_str).unwrap_or_default();
        let stack = links.stack_from(service, compose, parse_env(env)).ok()?;
        Some(port_pairs::published_in(&stack, reached))
    };
    let Some(published) = published_by(deployed, compose) else {
        return Ok(None);
    };
    let published = port_pairs::for_browsers(published);
    if port_pairs::is_reached(&published, domain.port, Protocol::Http) {
        return Ok(None);
    }
    let hostname = domain.hostname.clone();
    // Whatever starts first has the first port, and the name may never have led there.
    let before = Deployment::query()
        .filter(Deployment::service_id.eq(service.id))
        .filter(Deployment::action.eq("deploy"))
        .filter(Deployment::status.eq("succeeded"))
        .filter(Deployment::id.lt(deployed.id))
        .order_by(Deployment::id.desc())
        .first()
        .await?;
    let before = before.and_then(|before| published_by(&before, before.compose.as_deref()?));
    let part = before
        .as_deref()
        .and_then(|published| port_pairs::part_at(published, domain.port));
    let container = domain.container_port.and_then(|port| u16::try_from(port).ok());
    let Some((port, container_port)) = port_pairs::successor(&published, part, container) else {
        let (port, service) = (domain.port, &service.name);
        return Ok(Some(format!(
            "! {hostname} still leads to port {port}, where {service} no longer answers: whoever gets that port \
             answers under the name. It follows once {service} is deployed with a TCP port the proxy reaches."
        )));
    };

    let to = Change {
        proxy: Proxy::find_or_fail(domain.proxy_id).await?,
        outside: None,
        port: i64::from(port),
        container_port: Some(container_port),
        public_port: None,
        srv_service: None,
        proxied: false,
        middlewares: None,
    };
    let changed = change(hub, domain, to).await?;

    Ok(changed.map(|changed| match changed.failed {
        true => format!("! {hostname} should lead to port {port}: {}", changed.report),
        false => format!("{hostname} leads to port {port} now."),
    }))
}

/// Where the proxy reaches a service: its machine's WireGuard address. Services on the hub's
/// own machine have one once that machine joined the network.
pub async fn upstream(service: &Service) -> laravel::Result<Option<std::net::Ipv4Addr>> {
    Ok(Server::machine(service.server_id)
        .await?
        .as_ref()
        .and_then(Server::wireguard_ip))
}

/// The address the internet reaches the proxy's server on: its public WireGuard endpoint if
/// set, otherwise its SSH host. Addresses and names that mean something only at home or inside a
/// private network such as Tailscale don't count.
pub fn public_address(server: &Server) -> Option<String> {
    let fallback = (!server.local).then_some(server.host.as_str());

    public_host(server.wg_endpoint.as_deref().or(fallback)?)
}

fn public_host(value: &str) -> Option<String> {
    let endpoint = hub_ops::wireguard::endpoint(value).ok()?;
    let host = endpoint
        .rsplit_once(':')?
        .0
        .trim_start_matches('[')
        .trim_end_matches(']');

    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) if ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() => None,
        // Shared by a provider's customers, and what Tailscale gives out: 100.64.0.0/10.
        Ok(IpAddr::V4(ip)) if ip.octets()[0] == 100 && ip.octets()[1] & 0xc0 == 64 => None,
        Ok(IpAddr::V6(ip)) if ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local() => None,
        Ok(_) => Some(host.to_owned()),
        Err(_) => is_public_name(host).then(|| host.to_owned()),
    }
}

fn is_public_name(host: &str) -> bool {
    let name = host.trim_end_matches('.').to_ascii_lowercase();

    name.contains('.')
        && !certificates::is_local_name(&name)
        && ![".local", ".localdomain", ".localhost", ".ts.net"]
            .iter()
            .any(|ending| name.ends_with(ending))
}

/// Creates the records a domain needs in the zone that holds it: the hostname pointing at the
/// proxy, and an SRV record for raw services that name one. `Ok(None)` means no connected zone
/// holds the hostname, so the person points it themselves.
async fn publish_dns(
    domain: &ServiceDomain,
    proxy_server: &Server,
    zone: &dns::FoundZone,
) -> laravel::Result<Result<Option<String>, String>> {
    let Some(address) = public_address(proxy_server) else {
        return Ok(Err(format!(
            "{} has no public address; set its public endpoint so DNS can point at it",
            proxy_server.name
        )));
    };
    let (provider, zone) = match zone {
        Ok(Some(found)) => found,
        Ok(None) => return Ok(Ok(None)),
        Err(silent) => {
            let hostname = &domain.hostname;
            let (did, then) = (silent.did(), if silent.refused { "has a new one" } else { "answers" });
            return Ok(Err(format!(
                "{did}, so there is no record for {hostname} yet. Once it {then}, open Edit on the domain and save to make it."
            )));
        }
    };

    let mut created = Vec::new();
    for record in &wanted_records(domain, address) {
        match dns::claim(provider, zone, record, &domain.dns_owner()).await {
            Ok(managed) => created.push(format!("{} {}", managed.record_type, managed.name)),
            Err(error) => return Ok(Err(error.to_string())),
        }
    }

    Ok(Ok(Some(created.join(", "))))
}

/// Whether saving the domain makes a DNS record that is missing: the hub couldn't make it when the
/// name was added, and nobody else has.
pub async fn lacks_record(domain: &ServiceDomain) -> laravel::Result<bool> {
    Ok(domain.scope_kind() == Scope::Public
        && !keeps_records(domain).await?
        && matches!(dns::zone_without(&domain.hostname).await?, Ok(Some(_))))
}

async fn keeps_records(domain: &ServiceDomain) -> laravel::Result<bool> {
    ManagedDnsRecord::query()
        .filter(ManagedDnsRecord::owner.eq(domain.dns_owner()))
        .exists()
        .await
}

/// The account and zone with the records the hub keeps for a domain, or `None` when it keeps
/// none: then they are the person's own and stay as they are.
async fn kept_zone(domain: &ServiceDomain) -> laravel::Result<Result<Option<(DnsProvider, Zone)>, String>> {
    let Some(kept) = ManagedDnsRecord::query()
        .filter(ManagedDnsRecord::owner.eq(domain.dns_owner()))
        .first()
        .await?
    else {
        return Ok(Ok(None));
    };
    let provider = DnsProvider::find_or_fail(kept.dns_provider_id).await?;

    Ok(match dns::zone(&provider, &kept.zone_id).await {
        Ok(zone) => Ok(Some((provider, zone))),
        Err(error) => Err(error.to_string()),
    })
}

/// Makes the records the hub keeps for a domain say what they should now. They are changed in
/// place where that is possible, so the name goes on resolving.
async fn repoint_dns(
    domain: &ServiceDomain,
    proxy_server: &Server,
    (provider, zone): &(DnsProvider, Zone),
) -> laravel::Result<Result<(), String>> {
    let Some(address) = public_address(proxy_server) else {
        return Ok(Err(format!(
            "{} has no public address; set its public endpoint so DNS can point at it",
            proxy_server.name
        )));
    };
    let owner = domain.dns_owner();
    let mut kept = ManagedDnsRecord::query()
        .filter(ManagedDnsRecord::owner.eq(owner.as_str()))
        .get()
        .await?;
    let wanted: Vec<_> = wanted_records(domain, address)
        .into_iter()
        .map(|record| {
            let at = kept
                .iter()
                .position(|old| old.record_type == record.record_type && old.name == record.name);
            (at.map(|at| kept.swap_remove(at)), record)
        })
        .collect();

    // What is left goes first: a CNAME can't stand beside an address of the same name.
    for old in kept {
        if let Err(error) = dns::release(old).await {
            return Ok(Err(error.to_string()));
        }
    }
    for (old, record) in wanted {
        let written = match old {
            Some(old) => dns::renew(old, provider, zone, &record).await,
            None => dns::claim(provider, zone, &record, &owner).await.map(drop),
        };
        if let Err(error) = written {
            return Ok(Err(error.to_string()));
        }
    }

    Ok(Ok(()))
}

/// The hostname pointing at `address`, and an SRV record for a raw service that names one.
fn wanted_records(domain: &ServiceDomain, address: String) -> Vec<RecordInput> {
    let protocol = Protocol::parse(&domain.protocol).unwrap_or(Protocol::Http);
    let record_type = match address.parse::<IpAddr>() {
        Ok(IpAddr::V4(_)) => "A",
        Ok(IpAddr::V6(_)) => "AAAA",
        Err(_) => "CNAME",
    };
    let mut records = vec![RecordInput {
        record_type: record_type.into(),
        name: domain.hostname.clone(),
        content: address,
        ttl: 1,
        proxied: domain.proxied && protocol == Protocol::Http,
        priority: None,
        srv: None,
        comment: None,
    }];
    if let Some(srv_service) = domain.srv_service.as_deref().filter(|_| protocol != Protocol::Http) {
        records.push(RecordInput {
            record_type: "SRV".into(),
            name: format!("_{srv_service}._{}.{}", protocol.slug(), domain.hostname),
            content: domain.hostname.clone(),
            ttl: 1,
            proxied: false,
            priority: Some(0),
            srv: Some(Srv {
                priority: 0,
                weight: 5,
                port: u16::try_from(domain.public_port).unwrap_or_default(),
                target: domain.hostname.clone(),
            }),
            comment: None,
        });
    }

    records
}

#[cfg(test)]
mod tests {
    use super::{internal_name, public_host};

    #[test]
    fn internal_names_are_typeable_and_end_in_the_hash() {
        assert_eq!(
            internal_name("Project 1", "Mailing_1", "a1b2c3"),
            "project-1-mailing-1-a1b2c3.internal"
        );
        assert_eq!(internal_name("!!!", "", "a1b2c3"), "app-app-a1b2c3.internal");
        let long = internal_name(&"x".repeat(80), &"y".repeat(80), "a1b2c3");
        assert!(long.split('.').next().unwrap().len() <= 63);
    }

    #[test]
    fn dns_points_at_the_public_side_only() {
        assert_eq!(public_host("203.0.113.7").as_deref(), Some("203.0.113.7"));
        assert_eq!(public_host("192.168.1.5"), None);
        assert_eq!(public_host("127.0.0.1"), None);
        assert_eq!(public_host("vps.example.com:51820").as_deref(), Some("vps.example.com"));
        assert_eq!(public_host("[2001:db8::1]:51820").as_deref(), Some("2001:db8::1"));
        assert_eq!(public_host("fd00::1"), None);
        for local in [
            "nas",
            "homelab.lan",
            "Homelab.LAN.",
            "homelab.local",
            "nas.home.arpa",
            "vps.tail1234.ts.net",
            "100.64.0.1",
            "100.127.255.254",
            "0.0.0.0",
        ] {
            assert_eq!(public_host(local), None, "{local}");
        }
        assert_eq!(public_host("100.128.0.1").as_deref(), Some("100.128.0.1"));
    }
}
