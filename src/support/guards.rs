//! Where the proxies may ask whether a guarded domain's visitor is signed in. Whatever answers
//! there decides who gets in, so the address is written down only once the hub saw Authentik's
//! own web server on it, and dropped, from the proxies first, before a deploy or a stop leaves
//! it to anything else. A guard without an address answers 503, and so does one whose Authentik
//! can't be looked at: `reopen` lets people in again once it can.
//!
//! That address is what the proxies should ask. What each one does is in its `Proxy::guards`,
//! and an address stays Authentik's own until no proxy may be asking it any more.
//!
//! An outpost refuses a hostname with 404 until it heard of it, which takes seconds after Authentik
//! did. So a proxy starts to ask only once `meet` saw the outpost guard that very domain. Until
//! then a domain that was open stays as it was, for `SET_UP_WITHIN` at most, and one that was
//! guarded goes on asking where it did.

use std::collections::HashSet;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use hub_ops::compose::STACK_LABEL;
use hub_ops::proxy::{self, Protocol};
use hub_ops::{ContainerDetails, Stack, outpost};
use laravel::model::update;
use laravel::str::Uuid;
use laravel::task;
use laravel::time::{Timestamp, ToSpan};

use crate::config::hub::Hub;
use crate::models::{AuthentikSetup, Outpost, Proxy, Server, Service, ServiceDomain, ToldGuard, ToldGuards};
use crate::support::authentik_setup::{self, ReadyAuthentik};
use crate::support::authentik_shell::{shell, web_container};
use crate::support::deploys::{self, Action};
use crate::support::machines::Machine;
use crate::support::{authentik, proxies};

/// Machines and proxies the hub talks to at the same time in `reopen`.
const AT_ONCE: usize = 8;

/// How long `reopen` waits for one proxy.
const PUSH_PATIENCE: Duration = Duration::from_secs(45);

/// How long an outpost may take to guard a new domain. One that was open is closed after that.
const SET_UP_WITHIN: Duration = Duration::from_secs(3 * 60);
const SET_UP_POLL: Duration = Duration::from_secs(2);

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
    task::map(asked_by(&guarded), AT_ONCE, async |id| {
        if let Some(authentik) = Service::find(id).await? {
            look(hub, &authentik, NoAnswer::ChangesNothing).await?;
        }
        Ok::<_, laravel::Error>(())
    })
    .await?;
    let mut waiting: Vec<u64> = guarded
        .iter()
        .filter(|domain| domain.guarded_by_id != domain.authentik_id)
        .map(|domain| domain.proxy_id)
        .collect();
    waiting.sort_unstable();
    waiting.dedup();
    for proxy_id in waiting {
        for domain in meet(hub, proxy_id).await? {
            set_up_later(hub, &domain).await?;
        }
    }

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

/// What the domain's proxy should do about a sign-in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wanted {
    /// Nobody asked for one: anyone gets in.
    Open,
    /// Its first guard isn't there yet, so anyone still gets in, for a short time.
    SettingUp,
    Guard(ToldGuard),
}

impl Wanted {
    pub fn guard(self) -> Option<ToldGuard> {
        match self {
            Self::Guard(guard) => Some(guard),
            Self::Open | Self::SettingUp => None,
        }
    }
}

/// Without an Authentik seen where the proxy would ask, the domain is to stay closed: a guard
/// that got lost must never publish what it guarded, and any other app at that address might
/// answer every question with 200, which lets everyone in.
pub async fn wanted(domain: &ServiceDomain) -> laravel::Result<Wanted> {
    let protocol = Protocol::parse(&domain.protocol).unwrap_or(Protocol::Http);
    if protocol != Protocol::Http || !domain.is_guarded() {
        return Ok(Wanted::Open);
    }
    let asked = match (domain.authentik_id, domain.guarded_by_id) {
        (Some(_), Some(asked)) => Some(asked),
        (Some(_), None)
            if domain
                .open_until
                .is_some_and(|until| until > laravel::now().timestamp()) =>
        {
            return Ok(Wanted::SettingUp);
        }
        _ => None,
    };
    let setup = match asked {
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

    Ok(Wanted::Guard(ToldGuard {
        domain: domain.uuid,
        asks,
    }))
}

/// Until when a domain that is guarded from now on may stay open. One that already asked for a
/// sign-in, or was closed for lack of one, never opens.
pub fn open_until(domain: &ServiceDomain) -> Option<Timestamp> {
    let within = i64::try_from(SET_UP_WITHIN.as_secs()).unwrap_or_default().seconds();

    (!domain.is_guarded()).then(|| laravel::now().timestamp() + within)
}

/// The services whose outposts these domains ask, or are to ask.
fn asked_by(domains: &[ServiceDomain]) -> Vec<u64> {
    let mut ids: Vec<u64> = domains
        .iter()
        .flat_map(|domain| [domain.authentik_id, domain.guarded_by_id])
        .flatten()
        .collect();
    ids.sort_unstable();
    ids.dedup();

    ids
}

/// Asks the outposts about the guarded domains of a proxy that they weren't seen guarding yet.
/// Answers with the ones they still don't.
async fn meet(hub: &Hub, proxy_id: u64) -> laravel::Result<Vec<ServiceDomain>> {
    let mut waiting: Vec<ServiceDomain> = ServiceDomain::query()
        .filter(ServiceDomain::proxy_id.eq(proxy_id))
        .filter(ServiceDomain::authentik_id.is_not_null())
        .get()
        .await?
        .into_iter()
        .filter(|domain| domain.guarded_by_id != domain.authentik_id)
        .collect();
    let mut authentiks: Vec<u64> = waiting.iter().filter_map(|domain| domain.authentik_id).collect();
    authentiks.sort_unstable();
    authentiks.dedup();

    for id in authentiks {
        let Some(authentik) = Service::find(id).await? else {
            continue;
        };
        if outpost_address(&authentik).await?.is_none() {
            continue;
        }
        let hostnames: Vec<String> = waiting
            .iter()
            .filter(|domain| domain.authentik_id == Some(id))
            .map(|domain| domain.hostname.clone())
            .collect();
        let guarded = match shell().await {
            Ok(shell) => shell.guarded(hub, &authentik, &hostnames).await,
            Err(error) => Err(error),
        };
        let guarded = match guarded {
            Ok(guarded) => guarded,
            Err(error) => {
                tracing::warn!(%error, service = %authentik.name, "Couldn't ask an outpost what it guards");
                continue;
            }
        };
        for domain in waiting.iter().filter(|domain| guarded.contains(&domain.hostname)) {
            // It may have been given to another Authentik, or to none, meanwhile...
            let same = ServiceDomain::query()
                .filter(ServiceDomain::id.eq(domain.id))
                .filter(ServiceDomain::authentik_id.eq(id));
            update!(same {
                guarded_by_id: Some(id),
                open_until: None::<Timestamp>,
            })
            .await?;
        }
        waiting.retain(|domain| domain.authentik_id != Some(id) || !guarded.contains(&domain.hostname));
    }

    Ok(waiting)
}

/// Puts a guarded domain into Authentik and has its proxy ask for it. `false` when that didn't
/// work, and then `reopen` goes on trying.
pub async fn set_up(hub: &Hub, domain: &ServiceDomain, authentik: &ReadyAuthentik) -> laravel::Result<bool> {
    let Some(_mine) = SettingUp::begin(domain.uuid) else {
        return Ok(false);
    };
    let served = match authentik::sync_guard(hub, domain, authentik).await {
        Ok(_) => serve(hub, domain, authentik).await?,
        Err(error) => Err(error),
    };
    if let Err(error) = &served {
        tracing::warn!(%error, domain = %domain.hostname, "Couldn't set up a guard");
    }

    Ok(served.is_ok())
}

/// Waits until the outpost guards a domain that Authentik knows, and tells the proxy. `Err` says
/// what is missing; a domain that was open until now is closed then.
pub async fn serve(
    hub: &Hub,
    domain: &ServiceDomain,
    authentik: &ReadyAuthentik,
) -> laravel::Result<Result<(), String>> {
    let deadline = Instant::now() + SET_UP_WITHIN;
    loop {
        meet(hub, domain.proxy_id).await?;
        let now = ServiceDomain::find(domain.id).await?;
        let Some(now) = now.filter(|now| now.authentik_id == Some(authentik.id)) else {
            return Ok(Err("Its sign-in was changed meanwhile.".into()));
        };
        let guarded = now.guarded_by_id == now.authentik_id;
        if guarded || Instant::now() >= deadline {
            let pushed = proxies::sync_affected(hub, domain.proxy_id).await?;
            return Ok(match pushed {
                Ok(_) if guarded => Ok(()),
                Ok(_) => Err(format!(
                    "{} knows it, but doesn't answer for it yet, so the domain is closed. The hub goes on trying.",
                    authentik.name
                )),
                Err(error) => Err(format!(
                    "Authentik knows it, but its proxy didn't take the guard yet: {error}"
                )),
            });
        }
        task::sleep(SET_UP_POLL).await;
    }
}

/// `set_up` in the background, for a guard whose first try was cut off or took too long.
async fn set_up_later(hub: &Hub, domain: &ServiceDomain) -> laravel::Result<()> {
    if being_set_up().contains(&domain.uuid) {
        return Ok(());
    }
    let authentik = match domain.authentik_id {
        Some(id) => Service::find(id).await?,
        None => None,
    };
    let Some(Ok(authentik)) = (match authentik {
        Some(authentik) if outpost_address(&authentik).await?.is_some() => {
            Some(authentik_setup::ready(&authentik).await?)
        }
        _ => None,
    }) else {
        return Ok(());
    };

    let (hub, domain) = (hub.clone(), domain.clone());
    task::background(async move { set_up(&hub, &domain, &authentik).await.map(drop) })?;

    Ok(())
}

fn being_set_up() -> MutexGuard<'static, HashSet<Uuid>> {
    static DOMAINS: LazyLock<Mutex<HashSet<Uuid>>> = LazyLock::new(Mutex::default);

    DOMAINS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Keeps a domain in `being_set_up` until dropped.
struct SettingUp(Uuid);

impl SettingUp {
    fn begin(domain: Uuid) -> Option<Self> {
        // Not `then_some`: dropping the one it made in vain would wait for this very lock.
        being_set_up().insert(domain).then(|| Self(domain))
    }
}

impl Drop for SettingUp {
    fn drop(&mut self) {
        being_set_up().remove(&self.0);
    }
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
        guards.extend(wanted(&domain).await?.guard());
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

/// Looks at everything that guards a domain on this proxy, right before the proxy is told.
pub async fn look_on(hub: &Hub, proxy_id: u64, no_answer: NoAnswer) -> laravel::Result<()> {
    let domains = ServiceDomain::query()
        .filter(ServiceDomain::proxy_id.eq(proxy_id))
        .get()
        .await?;
    for id in asked_by(&domains) {
        if let Some(authentik) = Service::find(id).await? {
            look(hub, &authentik, no_answer).await?;
        }
    }

    meet(hub, proxy_id).await.map(drop)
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
        .filter(ServiceDomain::authentik_id.eq(authentik.id) | ServiceDomain::guarded_by_id.eq(authentik.id))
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
