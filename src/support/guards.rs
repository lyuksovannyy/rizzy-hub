//! Where the proxies may ask whether a guarded domain's visitor is signed in. Whatever answers
//! there decides who gets in, so the address is written down only once the hub saw Authentik's
//! own web server on it, and dropped, from the proxies first, before a deploy or a stop leaves
//! it to anything else. A guard without an address answers 503, and so does one whose Authentik
//! can't be looked at: `reopen` lets people in again once it can.
//!
//! That address is what the proxies should ask. What each one does is in its `Proxy::guards`,
//! and an address stays Authentik's own until no proxy may be asking it any more.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::time::Duration;

use hub_ops::compose::STACK_LABEL;
use hub_ops::proxy::{self, Protocol};
use hub_ops::{ContainerDetails, Stack, outpost};
use laravel::model::update;
use laravel::task;
use laravel::time::ToSpan;

use crate::config::hub::Hub;
use crate::models::{AuthentikSetup, Outpost, Proxy, Server, Service, ServiceDomain, ToldGuard, ToldGuards};
use crate::support::authentik_shell::{shell, web_container};
use crate::support::deploys::{self, Action};
use crate::support::machines::Machine;
use crate::support::proxies;

/// Machines and proxies the hub talks to at the same time in `reopen`.
const AT_ONCE: usize = 8;

/// How long `reopen` waits for one proxy.
const PUSH_PATIENCE: Duration = Duration::from_secs(45);

/// Where Traefik reaches Authentik's embedded outpost, as last verified.
fn seen_at(setup: &AuthentikSetup) -> Option<SocketAddrV4> {
    setup.outpost.as_ref()?.parse().ok()
}

async fn outpost_address(authentik: &Service) -> laravel::Result<Option<SocketAddrV4>> {
    let setup = AuthentikSetup::find_for(authentik).await?;

    Ok(setup.as_ref().and_then(seen_at))
}

/// What a machine that can't be asked means for the address known so far.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum NoAnswer {
    TakesItAway,
    /// For the look every minute: a short network trouble shouldn't close every domain, and
    /// through the hub nothing else gets that address meanwhile.
    ChangesNothing,
}

/// Looks where Authentik's web server listens and remembers it. Nothing there, something else
/// there or no way to look: each takes the address away. Only a deploy or stop that is under way
/// leaves what is known, because `close` decided about that one.
pub async fn verify(hub: &Hub, authentik: &Service) -> laravel::Result<Option<SocketAddrV4>> {
    look(hub, authentik, NoAnswer::TakesItAway).await
}

async fn look(hub: &Hub, authentik: &Service, no_answer: NoAnswer) -> laravel::Result<Option<SocketAddrV4>> {
    // The revision is read before the status: a deploy that starts in between and gives the
    // address up changes both, and then this look counts for nothing.
    let Some(setup) = AuthentikSetup::find_for(authentik).await? else {
        return Ok(None);
    };
    let deploying = Service::find(authentik.id)
        .await?
        .is_some_and(|authentik| authentik.status == "deploying");
    let leaves = setup
        .outpost_leaves_until
        .is_some_and(|until| until > laravel::now().timestamp());
    if deploying || leaves {
        return outpost_address(authentik).await;
    }

    let seen = match shell().await {
        Ok(shell) => shell.outpost(hub, authentik).await,
        Err(error) => Err(error),
    };
    let seen = match seen {
        Ok(seen) => seen,
        Err(error) => {
            tracing::warn!(%error, service = %authentik.name, "Couldn't look for Authentik's web server");
            match no_answer {
                NoAnswer::TakesItAway => None,
                NoAnswer::ChangesNothing => return Ok(seen_at(&setup)),
            }
        }
    };
    let seen = seen.map(|address| address.to_string());
    if seen != setup.outpost {
        record(&setup, seen).await?;
    }

    outpost_address(authentik).await
}

/// Looks again at every Authentik the proxies ask, or would ask if it were seen, then tells each
/// proxy that isn't known to have today's guards. That opens closed domains once their Authentik
/// is seen, and closes them when a proxy missed that it is gone. The web server runs this every
/// minute.
pub async fn reopen(hub: &Hub) -> laravel::Result<()> {
    let guarded = ServiceDomain::query()
        .filter(ServiceDomain::authentik_id.is_not_null())
        .get()
        .await?;
    let mut authentiks: Vec<u64> = guarded.into_iter().filter_map(|domain| domain.authentik_id).collect();
    authentiks.sort_unstable();
    authentiks.dedup();
    task::map(authentiks, AT_ONCE, async |id| {
        if let Some(authentik) = Service::find(id).await? {
            look(hub, &authentik, NoAnswer::ChangesNothing).await?;
        }
        Ok::<_, laravel::Error>(())
    })
    .await?;

    let mut behind = Vec::new();
    for proxy in Proxy::query().order_by(Proxy::id.asc()).get().await? {
        // Whoever pushes it now is telling it.
        if !proxies::is_being_pushed(&proxy) && is_behind(&proxy).await? {
            behind.push(proxy);
        }
    }
    task::map(behind, AT_ONCE, async |mut proxy| {
        // A push goes on by itself; one that hangs or breaks must not keep the others waiting.
        let push = proxies::sync_when(hub, &mut proxy, NoAnswer::ChangesNothing);
        let error = match task::timeout(PUSH_PATIENCE, push).await {
            Ok(Ok(Err(error))) => error,
            Ok(Err(error)) => error.to_string(),
            Ok(Ok(Ok(_))) | Err(_) => return Ok(()),
        };
        tracing::warn!(%error, proxy = %proxy.uuid, "A proxy didn't take its guarded domains");
        Ok::<_, laravel::Error>(())
    })
    .await?;

    Ok(())
}

/// What the domain's proxy should be told about its sign-in, `None` when anyone gets in. Without
/// an Authentik seen where the proxy would ask, the domain is to stay closed: a guard that got
/// lost must never publish what it guarded, and any other app at that address might answer every
/// question with 200, which lets everyone in.
pub async fn wanted(domain: &ServiceDomain) -> laravel::Result<Option<ToldGuard>> {
    let protocol = Protocol::parse(&domain.protocol).unwrap_or(Protocol::Http);
    if protocol != Protocol::Http || !domain.is_guarded() {
        return Ok(None);
    }
    let setup = match domain.authentik_id {
        Some(id) => {
            AuthentikSetup::query()
                .filter(AuthentikSetup::service_id.eq(id))
                .first()
                .await?
        }
        None => None,
    };
    let asks = setup.and_then(|setup| {
        Some(Outpost {
            authentik: setup.service_id,
            address: seen_at(&setup)?,
        })
    });

    Ok(Some(ToldGuard {
        domain: domain.uuid,
        asks,
    }))
}

/// Whether the proxy's server may have other guards than the ones it should.
async fn is_behind(proxy: &Proxy) -> laravel::Result<bool> {
    let domains = ServiceDomain::query()
        .filter(ServiceDomain::proxy_id.eq(proxy.id))
        .order_by(ServiceDomain::id.asc())
        .get()
        .await?;
    let mut guards = Vec::new();
    for domain in domains {
        guards.extend(wanted(&domain).await?);
    }
    let told = told(proxy);

    Ok(match told.settled() {
        Some(taken) => taken != guards,
        // One that never took anything and guards nothing is the owner's to start.
        None => told.taken.is_some() || !guards.is_empty() || told.outposts().next().is_some(),
    })
}

fn told(proxy: &Proxy) -> ToldGuards {
    proxy.guards.clone().unwrap_or_default()
}

/// Looks at every Authentik that guards a domain on this proxy.
pub async fn look_on(hub: &Hub, proxy_id: u64, no_answer: NoAnswer) -> laravel::Result<()> {
    let mut ids: Vec<u64> = ServiceDomain::query()
        .filter(ServiceDomain::proxy_id.eq(proxy_id))
        .get()
        .await?
        .into_iter()
        .filter_map(|domain| domain.authentik_id)
        .collect();
    ids.sort_unstable();
    ids.dedup();

    for id in ids {
        if let Some(authentik) = Service::find(id).await? {
            look(hub, &authentik, no_answer).await?;
        }
    }

    Ok(())
}

/// Before a deploy or a stop of `service`, with the `stack` a deploy is about to start: closes
/// the domains it guards if that takes Authentik's web server away from where the proxies ask,
/// and refuses to put anything where they ask another Authentik. `Err` says why nothing may be
/// changed yet.
pub async fn close_before(hub: &Hub, service: &Service, action: Action, stack: Option<&Stack>) -> Result<(), String> {
    if let Action::Remove { .. } = action {
        return Ok(());
    }
    if let Some(stack) = stack {
        refuse_taking(service, stack).await?;
    }

    close(hub, service, |address| {
        stack.is_some_and(|stack| outpost::is_served_by(stack, address))
    })
    .await
}

/// Makes sure no proxy asks `authentik` anywhere but where it `stays`. A proxy that already took
/// that isn't told again, so one that is unreachable doesn't keep Authentik from coming back.
async fn close(hub: &Hub, authentik: &Service, stays: impl Fn(SocketAddrV4) -> bool) -> Result<(), String> {
    let Some(setup) = AuthentikSetup::find_for(authentik).await.map_err(|e| e.to_string())? else {
        return Ok(());
    };
    let keeps_its_place = seen_at(&setup).is_some_and(&stays);
    if !keeps_its_place {
        forget(&setup).await.map_err(|e| e.to_string())?;
    }

    let guarded = ServiceDomain::query()
        .filter(ServiceDomain::authentik_id.eq(authentik.id))
        .get()
        .await
        .map_err(|e| e.to_string())?;
    let guards_on = |proxy: &Proxy| guarded.iter().any(|domain| domain.proxy_id == proxy.id);
    let is_unknown = |proxy: &Proxy| told(proxy).taken.is_none() && guards_on(proxy);
    let proxies = Proxy::query().get().await.map_err(|e| e.to_string())?;
    let returns =
        keeps_its_place || (proxies.iter().any(is_unknown) && returns_to_its_place(hub, authentik, &stays).await);
    let may_ask_elsewhere = |proxy: &Proxy| {
        (is_unknown(proxy) && !returns)
            || told(proxy)
                .outposts()
                .any(|outpost| outpost.authentik == authentik.id && !stays(outpost.address))
    };

    for mut proxy in proxies {
        // A push under way may have read the address before it was dropped, and not say so yet.
        let may_be_told = !keeps_its_place && proxy.pusher.is_some() && guards_on(&proxy);
        if !may_be_told && !may_ask_elsewhere(&proxy) {
            continue;
        }
        let pushed = proxies::sync(hub, &mut proxy).await.map_err(|e| e.to_string())?;
        if may_ask_elsewhere(&proxy) {
            return Err(format!(
                "{} may ask {} who is signed in, and couldn't be told to stop that first: {}\n\
                 Nothing was changed. Try again when that proxy answers. {WAY_OUT}",
                name_of(&proxy).await,
                authentik.name,
                pushed.err().unwrap_or_else(|| "it was changed again meanwhile".into())
            ));
        }
    }

    Ok(())
}

/// Whether Authentik's web server, down as it may be, was last put exactly where it `stays`. That
/// is where a proxy asks whose answers were never written down.
async fn returns_to_its_place(hub: &Hub, authentik: &Service, stays: impl Fn(SocketAddrV4) -> bool) -> bool {
    let look = async {
        let Some(machine) = proxies::upstream(authentik).await? else {
            return Ok(None);
        };
        let inspected = deploys::containers(authentik, hub)
            .await?
            .inspect(&web_container(authentik))
            .await
            .map_err(|error| laravel::Error::msg(error.to_string()))?;

        Ok::<_, laravel::Error>(inspected.and_then(|inspected| outpost::address_once_started(&inspected, machine)))
    };

    match look.await {
        Ok(address) => address.is_some_and(stays),
        Err(error) => {
            tracing::warn!(%error, service = %authentik.name, "Couldn't look where Authentik's web server was");
            false
        }
    }
}

/// What the owner can do about a proxy that will never answer again.
const WAY_OUT: &str = "If its server is gone for good, choose Forget for it on the Proxies page.";

async fn name_of(proxy: &Proxy) -> String {
    match Server::find(proxy.server_id).await {
        Ok(Some(server)) => format!("The proxy on {}", server.name),
        _ => "A proxy".into(),
    }
}

/// Starts, stops, restarts or removes one container by hand, under the rules of `close_before`.
/// A restart leaves Authentik where it is, so it closes nothing.
pub async fn act(
    hub: &Hub,
    machine: &Machine,
    container: &ContainerDetails,
    action: hub_ops::Action,
) -> Result<(), String> {
    use hub_ops::Action::{Remove, Restart, Start, Stop};

    let service = match container.labels.get(STACK_LABEL) {
        Some(stack) => Service::query()
            .filter(Service::app_name.eq(stack))
            .first()
            .await
            .map_err(|e| e.to_string())?,
        None => None,
    };

    let run = async || {
        machine
            .engine
            .act(&container.id, action)
            .await
            .map_err(|e| e.to_string())
    };
    match (action, &service) {
        // A restart starts one that was stopped, too.
        (Start | Restart, _) => {
            refuse_starting(machine, service.as_ref(), container).await?;
            run().await
        }
        (Stop | Remove, Some(authentik)) if container.name == web_container(authentik) => {
            leaving(authentik, true).await.map_err(|e| e.to_string())?;
            let done = match close(hub, authentik, |_| false).await {
                Ok(()) => run().await,
                Err(reason) => Err(reason),
            };
            leaving(authentik, false).await.map_err(|e| e.to_string())?;
            done
        }
        (Stop | Remove, _) => run().await,
    }
}

/// How long a web server that is being stopped by hand doesn't count, should the hub die before
/// it is done.
const LEAVES_WITHIN: i64 = 10;

/// Its container still runs while the proxies are told, and a push that looks would find it.
async fn leaving(authentik: &Service, leaves: bool) -> laravel::Result<()> {
    let setup = AuthentikSetup::query().filter(AuthentikSetup::service_id.eq(authentik.id));

    update!(setup {
        outpost_leaves_until: leaves.then(|| laravel::now().timestamp() + LEAVES_WITHIN.minutes()),
    })
    .await
    .map(drop)
}

/// An address only one Authentik may have, because a proxy asks it there or may still do.
struct Kept {
    outpost: Outpost,
    /// The proxy that wasn't told otherwise yet, when that is all that keeps it.
    by: Option<Proxy>,
}

impl Kept {
    async fn refusal(&self) -> String {
        let port = self.outpost.address.port();
        let authentik = match Service::find(self.outpost.authentik).await {
            Ok(Some(service)) => service.name,
            _ => "an Authentik that is gone".into(),
        };
        let Some(proxy) = &self.by else {
            return format!(
                "Port {port} on this machine is where the proxies ask {authentik} who is signed in. Pick another port, or stop {authentik} first."
            );
        };

        format!(
            "{} may still ask {authentik} on port {port} of this machine who is signed in: it hasn't answered since that changed. Pick another port, or try again once that proxy answers. {WAY_OUT}",
            name_of(proxy).await
        )
    }
}

async fn kept_on(machine: Ipv4Addr) -> laravel::Result<Vec<Kept>> {
    let seen = AuthentikSetup::query()
        .filter(AuthentikSetup::outpost.is_not_null())
        .get()
        .await?;
    let mut kept: Vec<Kept> = seen
        .iter()
        .filter_map(|setup| {
            let outpost = Outpost {
                authentik: setup.service_id,
                address: seen_at(setup)?,
            };
            Some(Kept { outpost, by: None })
        })
        .collect();
    for proxy in Proxy::query().order_by(Proxy::id.asc()).get().await? {
        for outpost in told(&proxy).outposts() {
            kept.push(Kept {
                outpost: outpost.clone(),
                by: Some(proxy.clone()),
            });
        }
    }
    kept.retain(|kept| *kept.outpost.address.ip() == machine);

    Ok(kept)
}

/// Another Authentik's address is not for this service, also while that one is down: whatever
/// answers there lets people into what it guards.
async fn refuse_taking(service: &Service, stack: &Stack) -> Result<(), String> {
    let Some(machine) = proxies::upstream(service).await.map_err(|e| e.to_string())? else {
        return Ok(());
    };
    for kept in kept_on(machine).await.map_err(|e| e.to_string())? {
        if kept.outpost.authentik != service.id && outpost::is_taken_by(stack, kept.outpost.address) {
            return Err(kept.refusal().await);
        }
    }

    Ok(())
}

/// The same for the raw routes of the proxy on that machine: each passes whatever is asked on its
/// port on to its own target. Names the routes that may not be served by their id, with the reason.
pub async fn refused_routes(config: &proxy::Proxy) -> laravel::Result<Vec<(u64, String)>> {
    let Some(machine) = config.wg_address else {
        return Ok(Vec::new());
    };
    let kept = kept_on(machine).await?;

    let mut refused = Vec::new();
    for route in config.routes.iter().filter(|route| route.protocol == Protocol::Tcp) {
        let listens_there = config.bind_address(route).is_none_or(|address| address == machine);
        let taken = kept
            .iter()
            .find(|kept| listens_there && kept.outpost.address.port() == route.public_port);
        if let Some(kept) = taken {
            refused.push((route.id, kept.refusal().await));
        }
    }

    Ok(refused)
}

/// The same for a container that exists already, which may be from before Authentik was there.
async fn refuse_starting(
    machine: &Machine,
    service: Option<&Service>,
    container: &ContainerDetails,
) -> Result<(), String> {
    let address = machine.wireguard_ip().await.map_err(|e| e.to_string())?;
    let Some(address) = address else {
        return Ok(());
    };
    let kept = kept_on(address).await.map_err(|e| e.to_string())?;
    if kept.is_empty() {
        return Ok(());
    }
    let inspected = machine.engine.inspect(&container.id).await.map_err(|e| e.to_string())?;
    let Some(inspected) = inspected else {
        return Ok(());
    };

    for kept in kept {
        let is_its_own = service.is_some_and(|service| service.id == kept.outpost.authentik)
            && outpost::address_once_started(&inspected, address) == Some(kept.outpost.address);
        if !is_its_own && outpost::is_taken_by_container(&inspected, kept.outpost.address) {
            return Err(kept.refusal().await);
        }
    }

    Ok(())
}

/// Drops the address, whatever a look that is under way finds.
async fn forget(setup: &AuthentikSetup) -> laravel::Result<()> {
    let mut setup = setup.clone();
    while record(&setup, None).await? == 0 {
        setup.refresh().await?;
    }

    Ok(())
}

async fn record(seen_from: &AuthentikSetup, outpost: Option<String>) -> laravel::Result<u64> {
    let unchanged = AuthentikSetup::query()
        .filter(AuthentikSetup::id.eq(seen_from.id))
        .filter(AuthentikSetup::outpost_revision.eq(seen_from.outpost_revision));

    update!(unchanged {
        outpost,
        outpost_revision: seen_from.outpost_revision + 1,
    })
    .await
}
