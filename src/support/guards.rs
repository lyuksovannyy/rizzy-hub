//! Where the proxies may ask whether a guarded domain's visitor is signed in. Whatever answers
//! there decides who gets in, so the address is written down only once the hub saw Authentik's
//! own web server on it, and dropped, from the proxies first, before a deploy or a stop leaves
//! it to anything else. A guard without an address answers 503, and so does one whose Authentik
//! can't be looked at: `reopen` lets people in again once it can.
//!
//! Next to Authentik's own web server there may be outposts on other servers (`Outpost`). A proxy
//! asks the one on its own server when there is one, and Authentik otherwise, under the same
//! rules: both are a `Keeper` here. One that stops answering keeps its domains, closed.
//!
//! That address is what the proxies should ask. What each one does is in its `Proxy::guards`,
//! and an address stays Authentik's own until no proxy may be asking it any more.
//!
//! An outpost refuses a hostname with 404 until it heard of it, which takes seconds after Authentik
//! did. So a proxy starts to ask only once `meet` saw the outpost guard that very domain. Until
//! then a domain that was open stays as it was, for `SET_UP_WITHIN` at most, and one that was
//! guarded goes on asking where it did.

use std::collections::{BTreeMap, HashSet};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use hub_ops::compose::STACK_LABEL;
use hub_ops::outpost::{self, Kind};
use hub_ops::proxy::{self, Protocol};
use hub_ops::{ContainerDetails, Stack};
use laravel::db;
use laravel::model::update;
use laravel::str::Uuid;
use laravel::task;
use laravel::time::{Timestamp, ToSpan};
use laravel::validation::invalid;
use serde::Serialize;

use crate::config::hub::Hub;
use crate::models::{
    Asked, AuthentikSetup, Outpost, Proxy, Server, Service, ServiceDomain, SetupState, ToldGuard, ToldGuards,
};
use crate::support::authentik_setup::{self, ReadyAuthentik};
use crate::support::authentik_shell::{outpost_container, shell};
use crate::support::deploys::{self, Action};
use crate::support::machines::Machine;
use crate::support::middlewares::{self, Pick};
use crate::support::sso_wiring::{self, Subject};
use crate::support::{authentik, outposts, proxies};

/// Machines and proxies the hub talks to at the same time in `reopen`.
const AT_ONCE: usize = 8;

/// How long `reopen` waits for one proxy.
const PUSH_PATIENCE: Duration = Duration::from_secs(45);

/// How long an outpost may take to guard a new domain. One that was open is closed after that.
const SET_UP_WITHIN: Duration = Duration::from_secs(3 * 60);
const SET_UP_POLL: Duration = Duration::from_secs(2);

/// What a proxy can ask for the sign-in: an Authentik, or an outpost of it on another server.
/// Either remembers where it was last seen answering.
#[derive(Clone)]
enum Keeper {
    Authentik(AuthentikSetup),
    Outpost(Outpost),
}

impl Keeper {
    async fn of(service_id: u64) -> laravel::Result<Option<Self>> {
        let outpost = Outpost::query()
            .filter(Outpost::service_id.eq(service_id))
            .first()
            .await?;
        if let Some(outpost) = outpost {
            return Ok(Some(Self::Outpost(outpost)));
        }
        let setup = AuthentikSetup::query()
            .filter(AuthentikSetup::service_id.eq(service_id))
            .first()
            .await?;

        Ok(setup.map(Self::Authentik))
    }

    fn kind(&self) -> Kind {
        match self {
            Self::Authentik(_) => Kind::Embedded,
            Self::Outpost(_) => Kind::Standalone,
        }
    }

    fn service_id(&self) -> u64 {
        match self {
            Self::Authentik(setup) => setup.service_id,
            Self::Outpost(outpost) => outpost.service_id,
        }
    }

    /// Where the proxies reach it, as last verified.
    fn seen_at(&self) -> Option<SocketAddrV4> {
        let address = match self {
            Self::Authentik(setup) => setup.outpost.as_ref(),
            Self::Outpost(outpost) => outpost.address.as_ref(),
        };

        address?.parse().ok()
    }

    fn asked(&self) -> Option<Asked> {
        Some(Asked {
            service: self.service_id(),
            address: self.seen_at()?,
        })
    }

    fn is_leaving(&self) -> bool {
        let until = match self {
            Self::Authentik(setup) => setup.outpost_leaves_until,
            Self::Outpost(outpost) => outpost.leaves_until,
        };

        until.is_some_and(|until| until > laravel::now().timestamp())
    }

    /// Its container still runs while the proxies are told, and a push that looks would find it.
    async fn leaving(&self, leaves: bool) -> laravel::Result<()> {
        let until = leaves.then(|| laravel::now().timestamp() + LEAVES_WITHIN.minutes());
        match self {
            Self::Authentik(setup) => {
                let setup = AuthentikSetup::query().filter(AuthentikSetup::id.eq(setup.id));
                update!(setup {
                    outpost_leaves_until: until
                })
                .await
            }
            Self::Outpost(outpost) => {
                let outpost = Outpost::query().filter(Outpost::id.eq(outpost.id));
                update!(outpost { leaves_until: until }).await
            }
        }
        .map(drop)
    }

    /// Writes down where it is, unless somebody else did since this was read.
    async fn record(&self, address: Option<SocketAddrV4>) -> laravel::Result<u64> {
        let address = address.map(|address| address.to_string());
        match self {
            Self::Authentik(setup) => {
                let unchanged = AuthentikSetup::query()
                    .filter(AuthentikSetup::id.eq(setup.id))
                    .filter(AuthentikSetup::outpost_revision.eq(setup.outpost_revision));
                update!(unchanged {
                    outpost: address,
                    outpost_revision: setup.outpost_revision + 1,
                })
                .await
            }
            Self::Outpost(outpost) => {
                let unchanged = Outpost::query()
                    .filter(Outpost::id.eq(outpost.id))
                    .filter(Outpost::address_revision.eq(outpost.address_revision));
                update!(unchanged {
                    address,
                    address_revision: outpost.address_revision + 1,
                })
                .await
            }
        }
    }

    /// Drops the address, whatever a look that is under way finds.
    async fn forget(&self) -> laravel::Result<()> {
        let mut now = self.clone();
        while now.record(None).await? == 0 {
            match &mut now {
                Self::Authentik(setup) => setup.refresh().await?,
                Self::Outpost(outpost) => outpost.refresh().await?,
            }
        }

        Ok(())
    }
}

/// Where the proxies reach a service that keeps the sign-in, as last verified.
pub async fn outpost_address(service: &Service) -> laravel::Result<Option<SocketAddrV4>> {
    Ok(Keeper::of(service.id).await?.and_then(|keeper| keeper.seen_at()))
}

/// The service that is to guard a domain: the outpost of its Authentik on the proxy's own
/// server, else that Authentik.
pub async fn keeper_of(domain: &ServiceDomain) -> laravel::Result<Option<u64>> {
    match domain.authentik_id {
        Some(authentik) => keeper_on(domain.proxy_id, authentik).await.map(Some),
        None => Ok(None),
    }
}

/// `keeper_of` for a domain of `authentik` on that proxy.
async fn keeper_on(proxy_id: u64, authentik: u64) -> laravel::Result<u64> {
    let Some(proxy) = Proxy::find(proxy_id).await? else {
        return Ok(authentik);
    };
    let beside = Outpost::query()
        .filter(Outpost::server_id.eq(proxy.server_id))
        .filter(Outpost::authentik_id.eq(authentik))
        .first()
        .await?
        .filter(Outpost::is_in_use);

    Ok(beside.map_or(authentik, |outpost| outpost.service_id))
}

/// What a machine that can't be asked means for the address known so far.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum NoAnswer {
    TakesItAway,
    /// For the look every minute: a short network trouble shouldn't close every domain, and
    /// through the hub nothing else gets that address meanwhile.
    ChangesNothing,
}

/// Looks where an Authentik or an outpost listens and remembers it. Nothing there, something else
/// there or no way to look: each takes the address away. Only a deploy or stop that is under way
/// leaves what is known, because `close` decided about that one.
pub async fn verify(hub: &Hub, service: &Service) -> laravel::Result<Option<SocketAddrV4>> {
    look(hub, service, NoAnswer::TakesItAway).await
}

pub(crate) async fn look(hub: &Hub, service: &Service, no_answer: NoAnswer) -> laravel::Result<Option<SocketAddrV4>> {
    // The revision is read before the status: a deploy that starts in between and gives the
    // address up changes both, and then this look counts for nothing.
    let Some(keeper) = Keeper::of(service.id).await? else {
        return Ok(None);
    };
    let deploying = Service::find(service.id)
        .await?
        .is_some_and(|service| ["deploying", "updating"].contains(&service.status.as_str()));
    if deploying || keeper.is_leaving() {
        return outpost_address(service).await;
    }

    let seen = match shell().await {
        Ok(shell) => shell.outpost(hub, service, keeper.kind()).await,
        Err(error) => Err(error),
    };
    let seen = match seen {
        Ok(seen) => seen,
        Err(error) => {
            tracing::warn!(%error, service = %service.name, "Couldn't look where the proxies ask for the sign-in");
            match no_answer {
                NoAnswer::TakesItAway => None,
                NoAnswer::ChangesNothing => return Ok(keeper.seen_at()),
            }
        }
    };
    if seen != keeper.seen_at() {
        keeper.record(seen).await?;
    }

    outpost_address(service).await
}

/// Looks again at every Authentik the proxies ask, or would ask if it were seen, then tells each
/// proxy that isn't known to have today's guards and middlewares. That opens closed domains once their
/// Authentik is seen, and closes them when a proxy missed that it is gone or that a password was asked
/// for. An Authentik that was never seen
/// is looked for before it guards anything, because its outposts need the address too. The web
/// server runs this every minute.
pub async fn reopen(hub: &Hub) -> laravel::Result<()> {
    let guarded = ServiceDomain::query()
        .filter(ServiceDomain::authentik_id.is_not_null())
        .get()
        .await?;
    outposts::check(hub).await?;
    let mut asked: Vec<u64> = guarded.iter().filter_map(|domain| domain.authentik_id).collect();
    asked.extend(asked_by(&guarded).await?);
    asked.extend(unseen().await?);
    asked.sort_unstable();
    asked.dedup();
    task::map(asked, AT_ONCE, async |id| {
        if let Some(authentik) = Service::find(id).await? {
            look(hub, &authentik, NoAnswer::ChangesNothing).await?;
        }
        Ok::<_, laravel::Error>(())
    })
    .await?;
    let mut waiting = Vec::new();
    for domain in &guarded {
        if domain.guarded_by_id != keeper_of(domain).await? {
            waiting.push(domain.proxy_id);
        }
    }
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
        tracing::warn!(%error, proxy = %proxy.uuid, "A proxy didn't take who gets into its domains");
        Ok::<_, laravel::Error>(())
    })
    .await?;

    Ok(())
}

/// The Authentiks that are set up and run, but whose address the hub doesn't know: their last
/// deploy was before it kept that, or the look after it came too early.
async fn unseen() -> laravel::Result<Vec<u64>> {
    let mut unseen = Vec::new();
    let setups = AuthentikSetup::query()
        .filter(AuthentikSetup::state.eq(SetupState::Ready))
        .filter(AuthentikSetup::outpost.is_null())
        .get()
        .await?;
    for setup in setups {
        if Service::find(setup.service_id)
            .await?
            .is_some_and(|service| service.status == "running")
        {
            unseen.push(setup.service_id);
        }
    }

    Ok(unseen)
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
    let keeper = match asked {
        Some(id) => Keeper::of(id).await?,
        None => None,
    };
    let asks = keeper.and_then(|keeper| keeper.asked());

    Ok(Wanted::Guard(ToldGuard {
        domain: domain.uuid,
        asks,
    }))
}

/// How a domain's visitors are met.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    Open,
    /// A new guard its Authentik doesn't know yet: still open.
    Setup,
    /// The same for a domain that never was open: it answers 503 until then.
    Starting,
    Guarded,
    /// Nothing can answer for the sign-in, which the proxy turns into a 503.
    Closed,
    /// The proxy didn't take its guard yet.
    Pending,
}

/// What counts is what the proxy took, not what it should do.
pub async fn standing(domain: &ServiceDomain, proxy: &Proxy) -> laravel::Result<Standing> {
    let wanted = match wanted(domain).await? {
        Wanted::Open => return Ok(Standing::Open),
        Wanted::SettingUp => return Ok(Standing::Setup),
        Wanted::Guard(wanted) => wanted,
    };
    let guard = match &proxy.guards {
        // Nobody wrote it down yet: a hub that was just updated does within a minute...
        None => Some(&wanted),
        Some(told) => told
            .settled()
            .and_then(|taken| taken.iter().find(|guard| guard.domain == domain.uuid)),
    };

    Ok(match guard.map(|guard| &guard.asks) {
        Some(Some(_)) => Standing::Guarded,
        Some(None) if domain.open_until.is_none() && being_set_up().contains(&domain.uuid) => Standing::Starting,
        Some(None) => Standing::Closed,
        None => Standing::Pending,
    })
}

/// Why `authentik` can't guard `domain` as it is: nobody would answer there, or it asks for a password
/// of its own already.
pub async fn unanswered(hub: &Hub, domain: &ServiceDomain, authentik: &Service) -> laravel::Result<Option<String>> {
    if let Some(password) = middlewares::of(domain.id)
        .await?
        .iter()
        .find(|pick| pick.asks_password())
    {
        return Ok(Some(format!(
            "{} asks for the password of {} already. Take that middleware off it first.",
            domain.hostname, password.name
        )));
    }

    unanswered_on(hub, domain.proxy_id, authentik).await
}

/// Why nobody could sign in to a domain on that proxy if `authentik` guarded it now: the hub doesn't
/// see that one, or the outpost that the proxy would ask.
pub async fn unanswered_on(hub: &Hub, proxy_id: u64, authentik: &Service) -> laravel::Result<Option<String>> {
    if verify(hub, authentik).await?.is_none() {
        return Ok(Some(format!(
            "The hub doesn't see {}'s web server on its machine's WireGuard address, so the proxy can't ask it. Deploy it again.",
            authentik.name
        )));
    }
    let keeper = match keeper_on(proxy_id, authentik.id).await? {
        id if id != authentik.id => Service::find(id).await?,
        _ => None,
    };
    let Some(outpost) = keeper else {
        return Ok(None);
    };

    Ok(match look(hub, &outpost, NoAnswer::ChangesNothing).await? {
        Some(_) => None,
        None => Some(format!(
            "{} doesn't answer, and the proxy of this domain would ask it. Start it, or remove it on the Single sign-on page, then try again.",
            outpost.name
        )),
    })
}

/// The sign-in a form asks for, once it is certain that it can be had.
pub struct Choice(Option<ReadyAuthentik>);

impl Choice {
    /// No sign-in, which can always be had.
    pub fn none() -> Self {
        Self(None)
    }

    pub fn signs_in(&self) -> bool {
        self.0.is_some()
    }

    pub fn authentik(self) -> Option<ReadyAuthentik> {
        self.0
    }
}

/// What a form's `authentik` means for a domain on that proxy: an install's service UUID, or empty for
/// no sign-in. `now` is the domain when it exists already. `None` when it stays as it is.
pub async fn asked_for(
    hub: &Hub,
    proxy_id: u64,
    protocol: Protocol,
    now: Option<&ServiceDomain>,
    authentik: Option<&str>,
) -> laravel::Result<Option<Choice>> {
    let chosen = match authentik.map(str::trim).filter(|value| !value.is_empty()) {
        None => None,
        Some(_) if protocol != Protocol::Http => {
            invalid!(authentik => "Only HTTPS domains can ask for a sign-in.");
        }
        Some(uuid) => match Service::by_uuid(uuid).await? {
            Some(service) => Some(service),
            None => invalid!(authentik => "Pick an Authentik install."),
        },
    };
    let is_guarded = now.is_some_and(ServiceDomain::is_guarded);
    let next = chosen.as_ref().map(|authentik| authentik.id);
    if now.and_then(|domain| domain.authentik_id) == next && is_guarded == next.is_some() {
        return Ok(None);
    }
    let Some(chosen) = chosen else {
        return Ok(Some(Choice::none()));
    };
    let ready = match authentik_setup::ready(&chosen).await? {
        Ok(ready) => ready,
        Err(reason) => invalid!(authentik => reason),
    };
    if let Some(reason) = unanswered_on(hub, proxy_id, &ready).await? {
        invalid!(authentik => reason);
    }

    Ok(Some(Choice(Some(ready))))
}

/// Puts Authentik's sign-in in front of a domain that exists, or takes it away. Authentik learns the
/// domain in the background, and its proxy starts to ask once the outpost guards it. The rules in
/// `replaced`, about who gets in, go with the same step: the sign-in takes their place, so the domain
/// was never open and isn't meanwhile. Answers with what happened and whether that failed.
pub async fn choose(
    hub: &Hub,
    mut domain: ServiceDomain,
    choice: Choice,
    replaced: &[Pick],
) -> laravel::Result<(String, bool)> {
    let authentik = choice.authentik();
    let previous = domain.authentik_id;
    let old_slug = authentik::slug_of_guard(&domain);
    let next = authentik.as_ref().map(|authentik| authentik.id);

    if next.is_none() {
        // First: a run that waits to wire it looks at this right before it guards the domain.
        sso_wiring::turned_off(&Subject::Guard(Box::new(domain.clone()))).await?;
    }
    db::transaction(async |_| {
        update!(domain {
            authentik_id: next,
            guarded: next.is_some(),
            guard_slug: next.map(|_| authentik::guard_slug(&domain.hostname)),
            // What guarded it goes on until the new one does.
            guarded_by_id: domain.guarded_by_id.filter(|_| next.is_some()),
            open_until: next.filter(|_| replaced.is_empty()).and_then(|_| open_until(&domain)),
        })
        .await?;
        for rule in replaced {
            middlewares::remove(domain.id, rule).await?;
        }
        Ok(())
    })
    .await?;
    let taken_away = match next {
        None => Some(proxies::sync_affected(hub, domain.proxy_id).await?),
        Some(_) => None,
    };

    let hostname = domain.hostname.clone();
    let hub = Hub::clone(hub);
    task::background(async move {
        let guarded = match &authentik {
            Some(authentik) => set_up(&hub, &domain, authentik).await?,
            None => true,
        };
        if guarded
            && let Some(old) = previous.filter(|id| Some(*id) != next)
            && let Some(old) = Service::find(old).await?
            && let Err(error) = authentik::forget_guard(&hub, &old_slug, &old).await
        {
            tracing::warn!(%error, domain = %domain.hostname, "couldn't remove the domain from Authentik");
        }
        Ok(())
    })?;

    Ok(match taken_away {
        Some(Err(error)) => (format!("Saved, but the proxy didn't take it: {error}"), true),
        Some(Ok(_)) => (format!("{hostname} no longer asks for a sign-in."), false),
        None => (
            format!(
                "Setting up the sign-in of {hostname}. Visitors are asked for it as soon as Authentik knows the domain, usually within 20 seconds."
            ),
            false,
        ),
    })
}

/// Until when a domain that is guarded from now on may stay open. One that already asked for a
/// sign-in, or was closed for lack of one, never opens.
pub fn open_until(domain: &ServiceDomain) -> Option<Timestamp> {
    let within = i64::try_from(SET_UP_WITHIN.as_secs()).unwrap_or_default().seconds();

    (!domain.is_guarded()).then(|| laravel::now().timestamp() + within)
}

/// The services these domains ask, or are to ask, for the sign-in.
async fn asked_by(domains: &[ServiceDomain]) -> laravel::Result<Vec<u64>> {
    let mut ids = Vec::new();
    for domain in domains.iter().filter(|domain| domain.authentik_id.is_some()) {
        ids.extend(keeper_of(domain).await?);
        ids.extend(domain.guarded_by_id);
    }
    ids.sort_unstable();
    ids.dedup();

    Ok(ids)
}

/// Asks about the guarded domains of a proxy that weren't seen guarded where they are to be yet.
/// Answers with the ones that still aren't.
async fn meet(hub: &Hub, proxy_id: u64) -> laravel::Result<Vec<ServiceDomain>> {
    let domains = ServiceDomain::query()
        .filter(ServiceDomain::proxy_id.eq(proxy_id))
        .filter(ServiceDomain::authentik_id.is_not_null())
        .get()
        .await?;
    let mut waiting: BTreeMap<u64, Vec<ServiceDomain>> = BTreeMap::new();
    for domain in domains {
        if let Some(id) = keeper_of(&domain).await?
            && domain.guarded_by_id != Some(id)
        {
            waiting.entry(id).or_default().push(domain);
        }
    }

    let mut left = Vec::new();
    for (id, mut domains) in waiting {
        let guarded = ask(hub, id, &domains).await?;
        for domain in domains.extract_if(.., |domain| guarded.contains(&domain.hostname)) {
            // It may have been given to another Authentik, or to none, meanwhile...
            let same = ServiceDomain::query()
                .filter(ServiceDomain::id.eq(domain.id))
                .filter(ServiceDomain::authentik_id.eq(domain.authentik_id));
            update!(same {
                guarded_by_id: Some(id),
                open_until: None::<Timestamp>,
            })
            .await?;
        }
        left.append(&mut domains);
    }

    Ok(left)
}

/// The hostnames of these domains that the service with this id is seen guarding.
async fn ask(hub: &Hub, id: u64, domains: &[ServiceDomain]) -> laravel::Result<Vec<String>> {
    let (Some(service), Some(keeper)) = (Service::find(id).await?, Keeper::of(id).await?) else {
        return Ok(Vec::new());
    };
    if keeper.seen_at().is_none() {
        return Ok(Vec::new());
    }
    let hostnames: Vec<String> = domains.iter().map(|domain| domain.hostname.clone()).collect();
    let guarded = match shell().await {
        Ok(shell) => shell.guarded(hub, &service, keeper.kind(), &hostnames).await,
        Err(error) => Err(error),
    };

    Ok(guarded.unwrap_or_else(|error| {
        tracing::warn!(%error, service = %service.name, "Couldn't ask an outpost what it guards");
        Vec::new()
    }))
}

/// Puts a guarded domain into Authentik and has its proxy ask for it. `false` when that didn't
/// work, and then `reopen` goes on trying.
pub async fn set_up(hub: &Hub, domain: &ServiceDomain, authentik: &ReadyAuthentik) -> laravel::Result<bool> {
    let Some(_mine) = SettingUp::begin(domain.uuid) else {
        return Ok(false);
    };
    let served = match authentik::connect_guard(hub, domain, authentik).await {
        Ok(group) => {
            let served = serve(hub, domain, authentik).await?;
            sso_wiring::record_guard(domain, authentik, group, served.is_ok()).await;
            served
        }
        Err(error) => {
            let subject = Subject::Guard(Box::new(domain.clone()));
            sso_wiring::record(&subject, authentik, &Err(error.clone())).await;
            Err(error)
        }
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
    // Authentik's own outpost has it now. It goes to where the proxy is to ask, and stays where it
    // still does.
    if let Err(error) = outposts::assign(hub, authentik).await {
        return Ok(Err(error));
    }
    let deadline = Instant::now() + SET_UP_WITHIN;
    loop {
        look_on(hub, domain.proxy_id, NoAnswer::ChangesNothing).await?;
        let now = ServiceDomain::find(domain.id).await?;
        let Some(now) = now.filter(|now| now.authentik_id == Some(authentik.id)) else {
            return Ok(Err("Its sign-in was changed meanwhile.".into()));
        };
        let guarded = now.guarded_by_id == keeper_of(&now).await?;
        if guarded || Instant::now() >= deadline {
            if let Err(error) = proxies::sync_affected(hub, domain.proxy_id).await? {
                return Ok(Err(format!("The proxy has not applied the sign-in yet: {error}")));
            }
            if !guarded {
                return Ok(Err(format!(
                    "{} knows it, but its outpost doesn't answer for it yet. Nobody gets in without a sign-in meanwhile, and the hub goes on trying.",
                    authentik.name
                )));
            }
            // Whoever guarded it before needn't any more...
            if domain
                .guarded_by_id
                .is_some_and(|before| Some(before) != now.guarded_by_id)
                && let Err(error) = outposts::assign(hub, authentik).await
            {
                tracing::warn!(%error, domain = %domain.hostname, "Couldn't take a guard off the outpost that had it");
            }
            return Ok(Ok(()));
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

/// Lets an outpost that just started answering take over the guards of its server, in the
/// background. Answers with their hostnames.
pub async fn take_over(hub: &Hub, outpost: &Outpost) -> laravel::Result<Vec<String>> {
    let mut moving = Vec::new();
    for proxy in Proxy::query()
        .filter(Proxy::server_id.eq(outpost.server_id))
        .get()
        .await?
    {
        let domains = ServiceDomain::query()
            .filter(ServiceDomain::proxy_id.eq(proxy.id))
            .filter(ServiceDomain::authentik_id.eq(outpost.authentik_id))
            .order_by(ServiceDomain::hostname.asc())
            .get()
            .await?;
        for domain in domains {
            if domain.guarded_by_id != Some(outpost.service_id) {
                set_up_later(hub, &domain).await?;
                moving.push(domain.hostname);
            }
        }
    }

    Ok(moving)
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

/// Whether the proxy's server may have other guards or middlewares than the ones it should.
async fn is_behind(proxy: &Proxy) -> laravel::Result<bool> {
    let domains = ServiceDomain::query()
        .filter(ServiceDomain::proxy_id.eq(proxy.id))
        .order_by(ServiceDomain::id.asc())
        .get()
        .await?;
    let told = told(proxy);
    if told
        .rules
        .keys()
        .any(|uuid| domains.iter().all(|domain| domain.uuid != *uuid))
    {
        return Ok(true);
    }
    let mut guards = Vec::new();
    for domain in domains {
        if !middlewares::are_taken(proxy, &domain, &middlewares::of(domain.id).await?) {
            return Ok(true);
        }
        guards.extend(wanted(&domain).await?.guard());
    }

    Ok(match told.settled() {
        Some(taken) => taken != guards,
        // One that never took anything and guards nothing is the owner's to start.
        None => told.taken.is_some() || !guards.is_empty() || told.asked().next().is_some(),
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
    for id in asked_by(&domains).await? {
        if let Some(service) = Service::find(id).await? {
            look(hub, &service, no_answer).await?;
        }
    }

    meet(hub, proxy_id).await.map(drop)
}

/// Before a deploy or a stop of `service`, with the `stack` a deploy is about to start: closes
/// the domains it guards if that takes it away from where the proxies ask, and refuses to put
/// anything where they ask another one. Before a removal, an outpost hands what it guards back to
/// its Authentik. `Err` says why nothing may be changed yet.
pub async fn close_before(hub: &Hub, service: &Service, action: Action, stack: Option<&Stack>) -> Result<(), String> {
    if let Action::Remove { .. } = action {
        return outposts::hand_back(hub, service).await;
    }
    if let Some(stack) = stack {
        refuse_taking(service, stack).await?;
    }

    close(hub, service, |kind, address| {
        stack.is_some_and(|stack| outpost::is_served_by(kind, stack, address))
    })
    .await
}

/// Makes Authentik itself guard what `outpost` does, which is no longer in use, and waits until
/// every proxy that asked the outpost took that.
pub async fn move_home(hub: &Hub, outpost: &Service, authentik: &Service) -> Result<(), String> {
    let text = |error: laravel::Error| error.to_string();
    let theirs = || {
        ServiceDomain::query()
            .filter(ServiceDomain::guarded_by_id.eq(outpost.id))
            .filter(ServiceDomain::authentik_id.eq(authentik.id))
            .order_by(ServiceDomain::hostname.asc())
            .get()
    };
    let moving = theirs().await.map_err(text)?;
    if !moving.is_empty() {
        let ready = authentik_setup::ready(authentik).await.map_err(text)??;
        outposts::assign(hub, &ready).await?;
        verify(hub, authentik).await.map_err(text)?;
    }
    let mut proxy_ids: Vec<u64> = moving.iter().map(|domain| domain.proxy_id).collect();
    proxy_ids.sort_unstable();
    proxy_ids.dedup();

    let deadline = Instant::now() + SET_UP_WITHIN;
    loop {
        for id in &proxy_ids {
            meet(hub, *id).await.map_err(text)?;
        }
        let left = theirs().await.map_err(text)?;
        if left.is_empty() {
            break;
        }
        if Instant::now() >= deadline {
            let hostnames: Vec<_> = left.into_iter().map(|domain| domain.hostname).collect();
            return Err(format!(
                "{} didn't take over the sign-in of {}, so nothing was removed. Check that it runs, then try again.",
                authentik.name,
                hostnames.join(", ")
            ));
        }
        task::sleep(SET_UP_POLL).await;
    }

    close(hub, outpost, |_, _| false).await
}

/// Makes sure no proxy asks `service`, an Authentik or an outpost, anywhere but where it `stays`. A
/// proxy that already took that isn't told again, so one that is unreachable doesn't keep it from
/// coming back.
async fn close(hub: &Hub, service: &Service, stays: impl Fn(Kind, SocketAddrV4) -> bool) -> Result<(), String> {
    let Some(keeper) = Keeper::of(service.id).await.map_err(|e| e.to_string())? else {
        return Ok(());
    };
    let stays = |address| stays(keeper.kind(), address);
    let keeps_its_place = keeper.seen_at().is_some_and(stays);
    if !keeps_its_place {
        keeper.forget().await.map_err(|e| e.to_string())?;
    }

    let guarded = ServiceDomain::query()
        .filter(ServiceDomain::authentik_id.eq(service.id) | ServiceDomain::guarded_by_id.eq(service.id))
        .get()
        .await
        .map_err(|e| e.to_string())?;
    let guards_on = |proxy: &Proxy| guarded.iter().any(|domain| domain.proxy_id == proxy.id);
    let is_unknown = |proxy: &Proxy| told(proxy).taken.is_none() && guards_on(proxy);
    let proxies = Proxy::query().get().await.map_err(|e| e.to_string())?;
    let returns = keeps_its_place
        || (proxies.iter().any(is_unknown) && returns_to_its_place(hub, service, keeper.kind(), stays).await);
    let may_ask_elsewhere = |proxy: &Proxy| {
        (is_unknown(proxy) && !returns)
            || told(proxy)
                .asked()
                .any(|asked| asked.service == service.id && !stays(asked.address))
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
                service.name,
                pushed.err().unwrap_or_else(|| "it was changed again meanwhile".into())
            ));
        }
    }
    if !keeps_its_place {
        until_taken().await.map_err(|e| e.to_string())?;
    }

    Ok(())
}

/// How long after a push Traefik may still serve what it had before. It reads its files at most
/// every two seconds (`providersThrottleDuration`), and a push writes two of them.
const TAKEN_WITHIN: Duration = Duration::from_secs(4);

/// Waits until every proxy serves what it was last told. One that still asks for a sign-in where
/// nothing listens any more answers its visitors with 500.
async fn until_taken() -> laravel::Result<()> {
    let last = Proxy::query()
        .get()
        .await?
        .into_iter()
        .filter_map(|proxy| proxy.synced_at)
        .max();
    let since = last.map(|last| Duration::try_from(Timestamp::now().duration_since(last)).unwrap_or_default());
    if let Some(left) = since.and_then(|since| TAKEN_WITHIN.checked_sub(since)) {
        task::sleep(left).await;
    }

    Ok(())
}

/// Whether the container of `service`, down as it may be, was last put exactly where it `stays`.
/// That is where a proxy asks whose answers were never written down.
async fn returns_to_its_place(hub: &Hub, service: &Service, kind: Kind, stays: impl Fn(SocketAddrV4) -> bool) -> bool {
    let look = async {
        let Some(machine) = proxies::upstream(service).await? else {
            return Ok(None);
        };
        let inspected = deploys::containers(service, hub)
            .await?
            .inspect(&outpost_container(service, kind))
            .await
            .map_err(|error| laravel::Error::msg(error.to_string()))?;

        Ok::<_, laravel::Error>(
            inspected.and_then(|inspected| outpost::address_once_started(kind, &inspected, machine)),
        )
    };

    match look.await {
        Ok(address) => address.is_some_and(stays),
        Err(error) => {
            tracing::warn!(%error, service = %service.name, "Couldn't look where the proxies asked for the sign-in");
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
    let keeper = match &service {
        Some(service) => Keeper::of(service.id).await.map_err(|e| e.to_string())?,
        None => None,
    };
    match (action, service.as_ref().zip(keeper)) {
        // A restart starts one that was stopped, too.
        (Start | Restart, _) => {
            let start = async {
                refuse_starting(machine, service.as_ref(), container).await?;
                run().await
            };
            let Some(service) = &service else {
                return start.await;
            };
            match deploys::by_hand(service, hub, start).await {
                Ok(Some(done)) => done,
                Ok(None) => Err(deploys::busy_message(service)
                    .await
                    .map_err(|e| e.to_string())?
                    .to_owned()),
                Err(error) => Err(error.to_string()),
            }
        }
        (Stop | Remove, Some((service, keeper))) if container.name == outpost_container(service, keeper.kind()) => {
            keeper.leaving(true).await.map_err(|e| e.to_string())?;
            let done = match close(hub, service, |_, _| false).await {
                Ok(()) => run().await,
                Err(reason) => Err(reason),
            };
            keeper.leaving(false).await.map_err(|e| e.to_string())?;
            done
        }
        (Stop | Remove, _) => run().await,
    }
}

/// How long an outpost that is being stopped by hand doesn't count, should the hub die before
/// it is done.
const LEAVES_WITHIN: i64 = 10;

/// An address only one keeper may have, because a proxy asks it there or may still do.
struct Kept {
    asked: Asked,
    /// The proxy that wasn't told otherwise yet, when that is all that keeps it.
    by: Option<Proxy>,
}

impl Kept {
    async fn refusal(&self) -> String {
        let port = self.asked.address.port();
        let authentik = match Service::find(self.asked.service).await {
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
    let setups = AuthentikSetup::query()
        .filter(AuthentikSetup::outpost.is_not_null())
        .get()
        .await?;
    let outposts = Outpost::query().filter(Outpost::address.is_not_null()).get().await?;
    let keepers = setups
        .into_iter()
        .map(Keeper::Authentik)
        .chain(outposts.into_iter().map(Keeper::Outpost));
    let mut kept: Vec<Kept> = keepers
        .filter_map(|keeper| {
            Some(Kept {
                asked: keeper.asked()?,
                by: None,
            })
        })
        .collect();
    for proxy in Proxy::query().order_by(Proxy::id.asc()).get().await? {
        for asked in told(&proxy).asked() {
            kept.push(Kept {
                asked: asked.clone(),
                by: Some(proxy.clone()),
            });
        }
    }
    kept.retain(|kept| *kept.asked.address.ip() == machine);

    Ok(kept)
}

/// Another Authentik's address is not for this service, also while that one is down: whatever
/// answers there lets people into what it guards.
async fn refuse_taking(service: &Service, stack: &Stack) -> Result<(), String> {
    let Some(machine) = proxies::upstream(service).await.map_err(|e| e.to_string())? else {
        return Ok(());
    };
    for kept in kept_on(machine).await.map_err(|e| e.to_string())? {
        if kept.asked.service != service.id && outpost::is_taken_by(stack, kept.asked.address) {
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
        let listens_there = config.bind_addresses(route).iter().any(|bind| bind.covers(machine));
        let taken = kept
            .iter()
            .find(|kept| listens_there && kept.asked.address.port() == route.public_port);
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

    let keeper = match service {
        Some(service) => Keeper::of(service.id).await.map_err(|e| e.to_string())?,
        None => None,
    };
    for kept in kept {
        let is_its_own = keeper.as_ref().is_some_and(|keeper| {
            keeper.service_id() == kept.asked.service
                && outpost::address_once_started(keeper.kind(), &inspected, address) == Some(kept.asked.address)
        });
        if !is_its_own && outpost::is_taken_by_container(&inspected, kept.asked.address) {
            return Err(kept.refusal().await);
        }
    }

    Ok(())
}
