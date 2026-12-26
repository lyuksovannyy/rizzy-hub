//! Connects everything that can sign in through the hub's Authentik to it: the hub itself first,
//! with the account that ran the setup, then the apps, then the domains Authentik guards. It runs
//! once a setup got ready, and for single targets whenever somebody asks.
//!
//! Every step takes a `ReadyAuthentik` and lets Authentik confirm that again, so nothing goes
//! anywhere before the setup is proven. One target that fails doesn't stop the others, and says
//! why on its row. A run claims each row with one conditional update, and stops at a row it lost;
//! `resume` goes on where a run was cut off.
//!
//! The hub never turns password logins off by itself, however well this went.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::time::Duration;

use laravel::config::app::Environment;
use laravel::db;
use laravel::model::{create, update};
use laravel::str::{Uuid, random};
use laravel::task;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::config::hub::Hub;
use crate::models::{
    AgentInstance, AuthentikSetup, Deployment, Proxy, Server, Service, ServiceDomain, SetupState, SsoIdentity,
    SsoProvider, SsoWiring, WiringState,
};
use crate::support::authentik::{self, AccessGroup, Client};
use crate::support::authentik_setup::{self, ReadyAuthentik};
use crate::support::catalog::{self, SignOn};
use crate::support::guards::Standing;
use crate::support::oidc::{self, Discovery, OwnHost};
use crate::support::operations::{self, BEAT, runner};
use crate::support::{certificates, deploys, guards, proxies};

const PANEL: &str = "panel";

/// How long the hub waits for Authentik's address to open after the setup: a new domain first
/// needs its certificate.
const ADDRESS_PATIENCE: Duration = Duration::from_secs(3 * 60);
const ADDRESS_POLL: Duration = Duration::from_secs(10);

/// How long an app's own deploy or backup may hold up connecting it.
const DEPLOY_PATIENCE: Duration = Duration::from_secs(30 * 60);
const DEPLOY_POLL: Duration = Duration::from_secs(3);

/// Something that can sign in through Authentik.
#[derive(Debug, Clone)]
pub enum Subject {
    Panel,
    App(Box<Service>),
    Guard(Box<ServiceDomain>),
}

impl Subject {
    pub fn target(&self) -> String {
        match self {
            Self::Panel => PANEL.to_owned(),
            Self::App(service) => format!("app:{}", service.uuid),
            Self::Guard(domain) => format!("guard:{}", domain.uuid),
        }
    }

    fn service_id(&self) -> Option<u64> {
        match self {
            Self::App(service) => Some(service.id),
            _ => None,
        }
    }

    fn domain_id(&self) -> Option<u64> {
        match self {
            Self::Guard(domain) => Some(domain.id),
            _ => None,
        }
    }

    /// The Authentik it is connected to now, whatever its row says.
    async fn connected_to(&self) -> laravel::Result<Option<u64>> {
        Ok(match self {
            Self::Panel => SsoWiring::of(PANEL)
                .await?
                .filter(|wiring| wiring.sso_provider_id.is_some())
                .map(|wiring| wiring.authentik_id),
            Self::App(service) => Service::find(service.id).await?.and_then(|now| now.authentik_id),
            Self::Guard(domain) => ServiceDomain::find(domain.id).await?.and_then(|now| now.authentik_id),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Panel,
    App,
    Guard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Wired,
    Queued,
    Wiring,
    Failed,
    NotWired,
    /// No Authentik's setup is ready.
    WaitingForAuthentik,
}

/// One line of what does, or could, sign in through Authentik.
#[derive(Debug, Clone, Serialize)]
pub struct Connection {
    pub target: String,
    pub kind: Kind,
    pub name: String,
    /// The catalog app it is, or the one behind the domain.
    pub app: Option<&'static str>,
    pub service: Option<Uuid>,
    /// The machine it runs on; `None` is the hub's own.
    pub server: Option<String>,
    pub state: State,
    /// Connected at this moment, whatever the last attempt to wire it came to.
    pub connected: bool,
    /// Something of a sign-in is set up here, even if its Authentik is gone, and can be taken away.
    pub attached: bool,
    /// The Authentik it is connected to, else the one it would be.
    pub authentik: Option<Uuid>,
    pub group: Option<String>,
    /// Where people are added to the group, in Authentik.
    pub group_url: Option<String>,
    pub wired_at: Option<Timestamp>,
    /// Why it failed, or what is left to do.
    pub problem: Option<String>,
    /// Why it can't be wired now.
    pub blocked: Option<String>,
    /// The row, for disconnecting the hub.
    pub wiring: Option<Uuid>,
    #[serde(skip)]
    subject: Option<Subject>,
    /// The panel is wired with an address the hub or Authentik no longer has.
    #[serde(skip)]
    moved: bool,
    /// Somebody disconnected it, so only asking for it connects it again.
    pub off: bool,
}

impl Connection {
    /// An app or a name that came after the setup and that nobody tried to connect yet. Setups
    /// from before the hub did this by itself don't know who ran them, and get no surprises.
    fn is_newer_than(&self, setup: &AuthentikSetup) -> bool {
        let Some(verified) = setup.verified_at.filter(|_| setup.user_id.is_some()) else {
            return false;
        };

        self.wiring.is_none()
            && self.state == State::NotWired
            && match &self.subject {
                Some(Subject::App(service)) => service.status == "running" && service.created_at > verified,
                Some(Subject::Guard(domain)) => domain.created_at > verified,
                _ => false,
            }
    }
}

/// Everything that signs in through Authentik or could: the hub, the apps, the domains.
pub async fn connections() -> laravel::Result<Vec<Connection>> {
    let installs = authentik::installs().await?;
    let mut ready = None;
    let mut waits = "Set up Authentik first.".to_owned();
    for install in &installs {
        match authentik_setup::ready(install).await? {
            Ok(install) => {
                ready = Some(install);
                break;
            }
            Err(reason) => waits = reason,
        }
    }
    let view = View {
        servers: Server::query()
            .get()
            .await?
            .into_iter()
            .map(|server| (server.id, server.name))
            .collect(),
        rows: SsoWiring::query()
            .get()
            .await?
            .into_iter()
            .map(|row| (row.target.clone(), row))
            .collect(),
        ready,
        waits,
        installs,
    };

    let mut found = vec![view.panel().await?];
    for installed in catalog::installed().await? {
        if installed.app.sign_on == SignOn::Oidc && Client::of(&installed.service).is_some() {
            found.push(view.app(installed.app, installed.service).await?);
        }
    }
    let agents: Vec<u64> = AgentInstance::query().pluck(AgentInstance::service_id).await?;
    let domains = ServiceDomain::query()
        .filter(ServiceDomain::protocol.eq("http"))
        .order_by(ServiceDomain::hostname.asc())
        .get()
        .await?;
    for domain in &domains {
        let agent = domain.service_id.filter(|id| agents.contains(id));
        if domain.is_guarded() || (agent.is_some() && domain.scope == "public") {
            let service = match domain.service_id {
                Some(id) => Service::find(id).await?,
                None => None,
            };
            let blocked = match agent {
                Some(_) if !domain.is_guarded() => breaks_links(domain, &domains, agents.len()),
                _ => None,
            };
            found.push(view.guard(domain, service, agent.is_some(), blocked).await?);
        }
    }
    for id in agents {
        let has_line = domains
            .iter()
            .any(|domain| domain.service_id == Some(id) && (domain.is_guarded() || domain.scope == "public"));
        if !has_line && let Some(service) = Service::find(id).await? {
            found.push(view.nameless_agent(service));
        }
    }

    Ok(found)
}

/// Other copies of T3 Code reach this one by its `.internal` name, else by its public one. A sign-in
/// in front of that would shut them out as well.
fn breaks_links(domain: &ServiceDomain, domains: &[ServiceDomain], agents: usize) -> Option<String> {
    let has_internal = domains
        .iter()
        .any(|other| other.service_id == domain.service_id && other.scope == "internal");

    (agents > 1 && !has_internal).then(|| {
        "The other T3 Codes reach it by this name, so a sign-in in front would cut their link. Deploy it once \
         its server has a proxy in reach: it gets a .internal name for them."
            .to_owned()
    })
}

struct View {
    /// Names of the servers by their id.
    servers: BTreeMap<u64, String>,
    rows: BTreeMap<String, SsoWiring>,
    ready: Option<ReadyAuthentik>,
    /// Why there is no ready one.
    waits: String,
    installs: Vec<Service>,
}

impl View {
    fn server_of(&self, service: &Service) -> Option<String> {
        self.servers.get(&service.server_id?).cloned()
    }

    async fn panel(&self) -> laravel::Result<Connection> {
        let row = self.rows.get(PANEL);
        let connected = row
            .filter(|row| row.sso_provider_id.is_some() && row.wired_at.is_some())
            .map(|row| row.authentik_id);
        let mut line = self.line(Subject::Panel, Kind::Panel, "Rizzy Hub".into(), connected);
        if line.state == State::Wired
            && let Some(row) = row
            && let Some(through) = self.installs.iter().find(|install| install.id == row.authentik_id)
            && panel_address(through).await?.ok() != row.address
        {
            line.state = State::Failed;
            line.problem = Some("The hub's address or Authentik's changed since. Wire it again.".into());
            line.moved = true;
        }
        if line.state == State::Wired
            && let Some(id) = row.and_then(|row| row.sso_provider_id)
            && SsoProvider::find(id).await?.is_some_and(|provider| !provider.enabled)
        {
            line.problem = Some("It is turned off in Settings, Sign-in.".into());
        }

        Ok(line)
    }

    async fn app(&self, app: &'static catalog::App, service: Service) -> laravel::Result<Connection> {
        let mut line = self.line(
            Subject::App(Box::new(service.clone())),
            Kind::App,
            service.name.clone(),
            service.authentik_id,
        );
        line.app = Some(app.key);
        line.service = Some(service.uuid);
        line.server = self.server_of(&service);
        line.attached |= authentik::is_stranded(&service);
        if authentik::is_stranded(&service) && line.state != State::Queued && line.state != State::Wiring {
            line.state = State::Failed;
            line.problem = Some("The Authentik it signed in through is gone.".into());
        }
        let row = self.rows.get(&line.target);
        // Connecting it waits for a deploy of its own, which may have ended without getting there.
        if line.state == State::Wiring && row.is_some_and(|row| row.runner.is_none()) && deploy_ended(&service).await? {
            line.state = State::Failed;
            line.problem = Some("Its last deploy ended before it was connected. Wire it again.".into());
        }

        Ok(line)
    }

    async fn guard(
        &self,
        domain: &ServiceDomain,
        service: Option<Service>,
        is_agent: bool,
        blocked: Option<String>,
    ) -> laravel::Result<Connection> {
        let mut line = self.line(
            Subject::Guard(Box::new(domain.clone())),
            Kind::Guard,
            domain.hostname.clone(),
            domain.authentik_id,
        );
        line.app = is_agent.then_some(catalog::T3_CODE.key);
        line.server = service.as_ref().and_then(|service| self.server_of(service));
        line.service = service.map(|service| service.uuid);
        line.attached = domain.is_guarded();
        line.blocked = line.blocked.or(blocked);
        if line.connected && line.state == State::Wired {
            let (state, problem) = served(domain).await?;
            line.state = state;
            line.problem = problem.or(line.problem);
        }
        if domain.guarded && domain.authentik_id.is_none() && line.state != State::Queued {
            line.state = State::Failed;
            line.problem = Some("Its Authentik is gone, so it stays closed to everyone.".into());
        }

        Ok(line)
    }

    fn nameless_agent(&self, service: Service) -> Connection {
        Connection {
            target: format!("guard:{}", service.uuid),
            kind: Kind::Guard,
            name: service.name.clone(),
            app: Some(catalog::T3_CODE.key),
            server: self.server_of(&service),
            service: Some(service.uuid),
            state: State::NotWired,
            connected: false,
            attached: false,
            authentik: None,
            group: None,
            group_url: None,
            wired_at: None,
            problem: None,
            blocked: Some(
                "Only a public domain can be guarded, and it has none. Linked copies use its .internal name.".into(),
            ),
            wiring: None,
            subject: None,
            moved: false,
            off: false,
        }
    }

    fn line(&self, subject: Subject, kind: Kind, name: String, connected_to: Option<u64>) -> Connection {
        let target = subject.target();
        let row = self.rows.get(&target);
        let connected = connected_to.is_some();
        let idle = match (connected, &self.ready) {
            (true, _) => State::Wired,
            (false, Some(_)) => State::NotWired,
            (false, None) => State::WaitingForAuthentik,
        };
        let state = match row.map(|row| row.state) {
            Some(WiringState::Queued) => State::Queued,
            Some(WiringState::Wiring) => State::Wiring,
            // A guard that Authentik took: how far its proxy got is asked, not remembered...
            Some(WiringState::Failed) if connected && row.is_some_and(|row| row.problem.is_none()) => idle,
            Some(WiringState::Failed) if idle != State::WaitingForAuthentik => State::Failed,
            _ => idle,
        };
        let through = match connected_to {
            Some(id) => self.installs.iter().find(|install| install.id == id),
            None => self.ready.as_deref(),
        };
        let group = row.filter(|_| connected).and_then(|row| row.group_name.clone());
        let group_url = row
            .filter(|_| connected)
            .and_then(|row| row.group_uuid.as_deref())
            .zip(through.and_then(authentik::root_url))
            .map(|(uuid, root)| format!("{root}if/admin/#/identity/groups/{uuid}"));
        let problem = match (state, row) {
            (State::Wired, _) if group.is_none() => {
                Some("Anyone with an account in Authentik gets in. Wire it again to limit that to a group.".to_owned())
            }
            (State::Wired | State::Failed, Some(row)) => row.problem.clone(),
            _ => None,
        };
        let blocked = match (&self.ready, connected_to) {
            (None, _) => Some(self.waits.clone()),
            (Some(ready), Some(id)) if ready.id != id => {
                Some("It signs in through another Authentik. Disconnect it there first.".into())
            }
            _ => None,
        };

        Connection {
            off: row.is_some_and(|row| {
                // Gone without the hub's doing, such as a sign-in provider removed in the settings.
                row.state == WiringState::Off || (row.state == WiringState::Wired && !connected)
            }),
            target,
            kind,
            name,
            app: None,
            service: None,
            server: None,
            state,
            connected,
            attached: connected,
            authentik: through.map(|install| install.uuid),
            group,
            group_url,
            wired_at: row.filter(|_| connected).and_then(|row| row.wired_at),
            problem,
            blocked,
            wiring: row.map(|row| row.uuid),
            moved: false,
            subject: Some(subject),
        }
    }
}

/// How far a guard that Authentik knows really is, whatever its row says: it needs an outpost that
/// answers and a proxy that asks it.
async fn served(domain: &ServiceDomain) -> laravel::Result<(State, Option<String>)> {
    let Some(proxy) = Proxy::find(domain.proxy_id).await? else {
        return Ok((State::Wired, None));
    };

    Ok(match guards::standing(domain, &proxy).await? {
        Standing::Guarded | Standing::Open => (State::Wired, None),
        Standing::Setup => (State::Wiring, None),
        Standing::Pending => (
            State::Failed,
            Some(
                "Authentik knows it, but its proxy didn't take the guard yet. The hub tries again every minute.".into(),
            ),
        ),
        Standing::Closed => {
            let asked = match domain.guarded_by_id {
                Some(id) => Some(id),
                None => guards::keeper_of(domain).await?,
            };
            let keeper = Service::find(asked.unwrap_or_default()).await?;
            let keeper = keeper.map_or_else(|| "Its Authentik".to_owned(), |keeper| keeper.name);
            let problem = format!("Nobody gets in: {keeper} doesn't answer for it. The hub looks again every minute.");
            (State::Failed, Some(problem))
        }
    })
}

/// Whether the app's latest deploy is over. One that succeeded still tells Authentik about the app
/// for a while, as long as its hub process shows signs of life.
async fn deploy_ended(service: &Service) -> laravel::Result<bool> {
    let latest = Deployment::query()
        .filter(Deployment::service_id.eq(service.id))
        .filter(Deployment::action.eq("deploy"))
        .order_by(Deployment::id.desc())
        .first()
        .await?;

    Ok(latest.is_some_and(|deploy| {
        !deploy.is_active()
            && (deploy.status == "failed"
                || operations::is_cut_off(deploy.runner.as_deref(), deploy.heartbeat_at, deploy.updated_at))
    }))
}

/// Whether any of these is on its way, or about to be, for a page that follows them.
pub async fn is_running(connections: &[Connection]) -> laravel::Result<bool> {
    let running = connections
        .iter()
        .any(|line| matches!(line.state, State::Queued | State::Wiring));

    Ok(running || is_due().await?)
}

/// Whether a setup just got ready and still has to connect everything.
async fn is_due() -> laravel::Result<bool> {
    AuthentikSetup::query()
        .filter(AuthentikSetup::state.eq(SetupState::Ready))
        .filter(AuthentikSetup::wiring_due.eq(true))
        .exists()
        .await
}

/// Authentik is ready after a deploy or at the end of its setup. A setup that just ended connects
/// everything; later only what was added since is, and the hub follows an address that changed.
/// Returns a line for the log.
pub async fn ready(hub: &Hub, authentik: &ReadyAuthentik) -> laravel::Result<Option<String>> {
    let started = match begin_due(authentik).await? {
        Some(run) => run.start(hub)?,
        None => 0,
    };

    Ok((started > 0).then(|| {
        format!("▸ Connecting {started} to Authentik, the hub itself first. Single sign-on shows how each one goes.")
    }))
}

async fn begin_due(authentik: &ReadyAuthentik) -> laravel::Result<Option<Run>> {
    let setup = AuthentikSetup::of(authentik).await?;
    let all = connections().await?;
    let chosen: Vec<Subject> = all
        .into_iter()
        .filter(|line| match line {
            _ if line.blocked.is_some() || line.off => false,
            // Its address changed. Anything else that failed waits for somebody to ask.
            _ if line.moved => true,
            // One without a group is told to Authentik again, and stays open to whom it was.
            _ if setup.wiring_due => line.state != State::Wired || line.group.is_none(),
            _ => line.is_newer_than(&setup),
        })
        .filter_map(|line| line.subject)
        .collect();
    let run = Run::claim(authentik, chosen, false).await?;
    if setup.wiring_due {
        // Only now: a hub that stopped before this finds the setup still waiting for it.
        update!(AuthentikSetup::query().filter(AuthentikSetup::id.eq(setup.id)) {
            wiring_due: false
        })
        .await?;
    }

    Ok(run)
}

/// Wires the `targets` somebody asked for, or with none everything that isn't wired and wasn't
/// disconnected. Only asking for it by name limits something that everybody could sign in to.
/// Answers how many it started; `Err` says why one of them can't be.
pub async fn start(
    hub: &Hub,
    authentik: &ReadyAuthentik,
    targets: &[String],
) -> laravel::Result<Result<usize, String>> {
    let mut chosen = Vec::new();
    for line in connections().await? {
        let asked = match targets.is_empty() {
            true => !line.off && line.state != State::Wired,
            false => targets.contains(&line.target),
        };
        if !asked {
            continue;
        }
        match (line.blocked, line.subject) {
            (None, Some(subject)) => chosen.push(subject),
            (Some(reason), _) if !targets.is_empty() => return Ok(Err(reason)),
            _ => {}
        }
    }

    Ok(Ok(match Run::claim(authentik, chosen, !targets.is_empty()).await? {
        Some(run) => run.start(hub)?,
        None => 0,
    }))
}

/// Whether a run was cut off, or a ready setup still has to connect everything.
pub async fn has_leftovers() -> laravel::Result<bool> {
    Ok(is_due().await? || !left_over().await?.is_empty())
}

async fn left_over() -> laravel::Result<Vec<SsoWiring>> {
    let claimed = SsoWiring::query()
        .filter(SsoWiring::state.is_in([WiringState::Queued, WiringState::Wiring]))
        .filter(!SsoWiring::runner.is_null())
        .order_by(SsoWiring::id.asc())
        .get()
        .await?;

    Ok(claimed.into_iter().filter(SsoWiring::is_cut_off).collect())
}

/// Goes on with what a stopped hub process left, and ends once that is done: the scheduler leaves
/// background work only seconds.
pub async fn resume(hub: &Hub) -> laravel::Result<()> {
    let mut left: BTreeMap<u64, Vec<String>> = BTreeMap::new();
    for row in left_over().await? {
        left.entry(row.authentik_id).or_default().push(row.target);
    }
    for (id, targets) in left {
        let reason = match Service::find(id).await? {
            Some(authentik) => match authentik_setup::ready(&authentik).await? {
                Ok(ready) => {
                    let subjects = connections()
                        .await?
                        .into_iter()
                        .filter(|line| targets.contains(&line.target))
                        .filter_map(|line| line.subject)
                        .collect();
                    if let Some(run) = Run::claim(&ready, subjects, false).await? {
                        run.work(hub).await?;
                    }
                    continue;
                }
                Err(reason) => reason,
            },
            None => continue,
        };
        for row in left_over().await?.into_iter().filter(|row| row.authentik_id == id) {
            update!(as_seen(&row) {
                state: WiringState::Failed,
                problem: Some(reason.clone()),
                runner: None,
                heartbeat_at: None,
            })
            .await?;
        }
    }

    let ready = AuthentikSetup::query().filter(AuthentikSetup::state.eq(SetupState::Ready));
    for setup in ready.get().await? {
        if let Some(authentik) = Service::find(setup.service_id).await?
            && let Ok(ready) = authentik_setup::ready(&authentik).await?
            && let Some(run) = begin_due(&ready).await?
        {
            run.work(hub).await?;
        }
    }

    Ok(())
}

/// The row as long as nobody changed who has it.
fn as_seen(row: &SsoWiring) -> db::Builder<SsoWiring> {
    SsoWiring::query()
        .filter(SsoWiring::id.eq(row.id))
        .filter(SsoWiring::state.eq(row.state))
        .filter(SsoWiring::runner.eq(row.runner.clone()))
        .filter(SsoWiring::heartbeat_at.eq(row.heartbeat_at))
}

/// Targets one run has claimed, in the order it wires them.
struct Run {
    authentik: ReadyAuthentik,
    runner: String,
    /// Each with the state its row had before.
    claimed: Vec<(Subject, Option<WiringState>)>,
}

impl Run {
    /// Takes those of `subjects` nobody is wiring. `None` when that leaves none. `limit` is for what
    /// is connected already, and may be open to everybody.
    async fn claim(authentik: &ReadyAuthentik, subjects: Vec<Subject>, limit: bool) -> laravel::Result<Option<Self>> {
        let runner = runner();
        let mut claimed = Vec::new();
        for subject in subjects {
            let limited = limit || subject.connected_to().await?.is_none();
            if let Some(before) = claim(&subject, authentik, &runner, limited).await? {
                claimed.push((subject, before));
            }
        }

        Ok((!claimed.is_empty()).then(|| Self {
            authentik: authentik.clone(),
            runner,
            claimed,
        }))
    }

    /// Does the work in the background and answers how much there is.
    fn start(self, hub: &Hub) -> laravel::Result<usize> {
        let (hub, count) = (hub.clone(), self.claimed.len());
        task::background(Box::pin(async move { self.work(&hub).await }))?;

        Ok(count)
    }

    async fn work(self, hub: &Hub) -> laravel::Result<()> {
        let mine = || SsoWiring::query().filter(SsoWiring::runner.eq(Some(self.runner.clone())));
        let beat = || async move {
            update!(mine() {
                heartbeat_at: laravel::now()
            })
            .await
            .map(drop)
        };
        let work = async {
            // Waiting minutes for an Authentik that starts is worth it once, not for every target.
            let mut patient = true;
            for (subject, before) in &self.claimed {
                let row = || mine().filter(SsoWiring::target.eq(subject.target()));
                let queued = row().filter(SsoWiring::state.eq(WiringState::Queued));
                if update!(queued {
                    state: WiringState::Wiring
                })
                .await?
                    == 0
                {
                    continue;
                }
                // Asked before each target, because the ones before it can take minutes.
                let confirmed = match patient {
                    true => authentik_setup::confirm(hub, &self.authentik).await,
                    false => authentik_setup::confirm_now(hub, &self.authentik).await,
                };
                patient = confirmed.is_ok();
                let outcome = match confirmed {
                    Ok(()) => Box::pin(self.wire(hub, subject, *before)).await,
                    Err(error) => Err(format!(
                        "{} didn't confirm that it is ready, so nothing was sent to it. {error}",
                        self.authentik.name
                    )),
                };
                // An app or a domain recorded how it went by itself, and the row isn't this run's
                // any more then.
                match outcome {
                    Ok(Wired::Recorded) => {
                        update!(row() {
                            state: WiringState::Failed,
                            problem: Some("Its deploy ended without connecting it. The deploy's log says why."),
                            runner: None,
                            heartbeat_at: None,
                        })
                        .await?;
                    }
                    Ok(Wired::Panel { group, address, left }) => {
                        update!(row() {
                            state: WiringState::Wired,
                            group_name: Some(group.name),
                            group_uuid: Some(group.uuid),
                            address: Some(address),
                            problem: left,
                            wired_at: laravel::now(),
                            runner: None,
                            heartbeat_at: None,
                        })
                        .await?;
                    }
                    Err(problem) => {
                        tracing::warn!(what = %subject.target(), %problem, "couldn't connect something to Authentik");
                        update!(row() {
                            state: WiringState::Failed,
                            problem: Some(problem),
                            runner: None,
                            heartbeat_at: None,
                        })
                        .await?;
                    }
                }
            }
            Ok(())
        };

        operations::alive(Some(self.runner.clone()), BEAT, beat, work).await
    }

    async fn wire(&self, hub: &Hub, subject: &Subject, before: Option<WiringState>) -> Result<Wired, String> {
        // Boxed: each of these is a long way through the hub, and together they fill a stack.
        match subject {
            Subject::Panel => Box::pin(self.wire_panel(hub)).await,
            Subject::App(service) => Box::pin(self.wire_app(hub, service, before)).await,
            Subject::Guard(domain) => Box::pin(self.wire_guard(hub, domain)).await,
        }
    }

    /// The hub's own client in Authentik, the sign-in provider for it, and the link of the account
    /// that ran the setup. The provider stays off until Authentik answers at its address, so the
    /// login page never offers what can't work.
    async fn wire_panel(&self, hub: &Hub) -> Result<Wired, String> {
        let address = panel_address(&self.authentik).await.map_err(said)??;
        let issuer = issuer_in(&address);
        let mut provider = db::transaction(async |_| self.panel_provider(&address).await)
            .await
            .map_err(said)??;
        let secret = provider
            .client_secret
            .reveal()
            .ok_or("The stored client secret can't be decrypted, because APP_KEY has changed.")?;

        let group = authentik::push_panel(
            hub,
            &self.authentik,
            &provider.client_id,
            &secret,
            &oidc::redirect_uri(),
        )
        .await?;
        let access = provider.access().await.map_err(said)?;
        answers(issuer, &access).await?;

        let left = db::transaction(async |_| {
            SsoProvider::take_turn().await?;
            // Changed or removed in the settings meanwhile.
            let Some(mut now) = SsoProvider::find(provider.id).await? else {
                return Ok(Err("The sign-in provider was removed meanwhile.".to_owned()));
            };
            if now.registration() != provider.registration() {
                return Ok(Err("The sign-in provider was changed meanwhile.".to_owned()));
            }
            // One that worked before and is off was turned off by somebody.
            let worked = SsoWiring::of(PANEL).await?.is_some_and(|row| row.wired_at.is_some());
            if !worked {
                update!(now { enabled: true }).await?;
            }
            link_admin(&now, &self.authentik).await.map(Ok)
        })
        .await
        .map_err(said)??;

        Ok(Wired::Panel { group, address, left })
    }

    /// The hub's sign-in provider for this Authentik, made or brought up to date.
    async fn panel_provider(&self, address: &str) -> laravel::Result<Result<SsoProvider, String>> {
        let issuer = issuer_in(address);
        SsoProvider::take_turn().await?;
        let mine = SsoWiring::query()
            .filter(SsoWiring::target.eq(PANEL))
            .filter(SsoWiring::runner.eq(Some(self.runner.clone())));
        let Some(row) = mine.first().await? else {
            return Ok(Err(operations::LOST.into()));
        };
        // One that somebody pointed at another provider since is theirs now, with its accounts.
        let wired_with = row.address.as_deref().map(issuer_in);
        let known = match row.sso_provider_id {
            Some(id) => SsoProvider::find(id).await?,
            None => None,
        }
        .filter(|known| known.issuer == issuer || Some(known.issuer.as_str()) == wired_with);
        // One added by hand for the same application signs the same people in.
        let known = match known {
            Some(known) => Some(known),
            None => {
                SsoProvider::query()
                    .filter(SsoProvider::issuer.eq(issuer))
                    .order_by(SsoProvider::id.asc())
                    .first()
                    .await?
            }
        };

        let provider = match known {
            None => {
                create!(SsoProvider {
                    name: "Authentik",
                    issuer,
                    client_id: random(40),
                    client_secret: random(64).as_str(),
                    scopes: "openid email",
                    enabled: false,
                    on_local_network: Some(false),
                })
                .await?
            }
            Some(mut known) => {
                let lost = known.client_secret.reveal().is_none();
                if (known.issuer != issuer || lost) && known.required_since.is_some() {
                    return Ok(Err(
                        "Password logins are off and rest on this sign-in, so the hub doesn't change it. Allow \
                         passwords in Settings, Sign-in, then wire it again."
                            .into(),
                    ));
                }
                // The accounts linked to it stay: it is the same Authentik, as it confirmed itself,
                // and their subjects are its own ids of them.
                if known.issuer != issuer {
                    update!(known {
                        issuer,
                        on_local_network: Some(false),
                        discovery: None::<Discovery>,
                    })
                    .await?;
                }
                if lost {
                    let secret = random(64);
                    update!(known {
                        client_secret: secret.as_str()
                    })
                    .await?;
                }
                known
            }
        };
        let same = row.sso_provider_id == Some(provider.id);
        update!(SsoWiring::query().filter(SsoWiring::id.eq(row.id)) {
            sso_provider_id: Some(provider.id),
            address: Some(address.to_owned()),
            wired_at: row.wired_at.filter(|_| same),
        })
        .await?;

        Ok(Ok(provider))
    }

    /// Whether the target is still this run's: somebody may have disconnected it. In a transaction
    /// it stays so until that ends.
    async fn still_has(&self, subject: &Subject) -> laravel::Result<bool> {
        let row = SsoWiring::query()
            .filter(SsoWiring::target.eq(subject.target()))
            .filter(SsoWiring::runner.eq(Some(self.runner.clone())));

        Ok(update!(row {
            heartbeat_at: laravel::now()
        })
        .await?
            == 1)
    }

    /// Links an app the hub installed, with a deploy of its own. One that is linked already is only
    /// told to Authentik again, unless the last try didn't get that far.
    async fn wire_app(&self, hub: &Hub, service: &Service, before: Option<WiringState>) -> Result<Wired, String> {
        let authentik = &self.authentik;
        let deadline = tokio::time::Instant::now() + DEPLOY_PATIENCE;
        while deploys::busy(service).await.map_err(said)? {
            if tokio::time::Instant::now() >= deadline {
                return Err("Something else kept it busy for half an hour. Wire it again.".into());
            }
            task::sleep(DEPLOY_POLL).await;
        }
        let mut service = Service::find(service.id)
            .await
            .map_err(said)?
            .ok_or("It was removed meanwhile.")?;
        if service.status != "running" {
            return Err(format!(
                "{} isn't running. Deploy it, then wire it again.",
                service.name
            ));
        }

        let linked = service.authentik_id == Some(authentik.id) && service.variables().contains_key("SSO_CLIENT_ID");
        if linked && matches!(before, None | Some(WiringState::Wired | WiringState::Off)) {
            return authentik::sync_client(hub, &service, authentik)
                .await
                .map(|_| Wired::Recorded);
        }

        // Claimed before it is linked, so no rollback or other deploy works with the old variables.
        let mut deployment = loop {
            if let Some(claimed) = deploys::claim(&service, "deploy", deploys::Trigger::Hub)
                .await
                .map_err(said)?
            {
                break claimed;
            }
            if tokio::time::Instant::now() >= deadline {
                return Err("Something else kept it busy for half an hour. Wire it again.".into());
            }
            task::sleep(DEPLOY_POLL).await;
        };
        let link = async {
            service.refresh().await.map_err(said)?;
            let subject = Subject::App(Box::new(service.clone()));
            if !self.still_has(&subject).await.map_err(said)? {
                return Err(DISCONNECTED.into());
            }
            authentik::link(hub, &mut service, authentik).await
        };
        let linked = operations::alive(deployment.runner.clone(), BEAT, || deploys::beat(&deployment), link).await;
        if let Err(reason) = linked {
            deployment.delete().await.map_err(said)?;
            deploys::run_waiting(service.id, hub.clone()).await.map_err(said)?;
            return Err(reason);
        }
        // This goes on until the deploy's own follow-up has told Authentik about the app.
        deploys::running(deployment.id, deploys::Action::Deploy, hub.clone())
            .await
            .map_err(said)?;
        deployment.refresh().await.map_err(said)?;

        match deployment.status == "succeeded" {
            true => Ok(Wired::Recorded),
            false => Err(format!(
                "Its deploy failed, so {} doesn't sign in through Authentik yet. The deploy's log says why.",
                service.name
            )),
        }
    }

    /// Puts a guard in front of a domain that has none, or tells Authentik about the one it has.
    /// Authentik learns of it before the proxy does, so visitors never meet a guard it doesn't know.
    async fn wire_guard(&self, hub: &Hub, domain: &ServiceDomain) -> Result<Wired, String> {
        let authentik = &self.authentik;
        let mut domain = ServiceDomain::find(domain.id)
            .await
            .map_err(said)?
            .ok_or("It was removed meanwhile.")?;
        if domain.authentik_id == Some(authentik.id) {
            let group = authentik::connect_guard(hub, &domain, authentik).await?;
            return serve_guard(hub, authentik, domain, group).await;
        }
        if let Some(reason) = guards::unanswered(hub, &domain, authentik).await.map_err(said)? {
            return Err(reason);
        }

        let was_guarded = domain.guarded;
        let free = ServiceDomain::query()
            .filter(ServiceDomain::id.eq(domain.id))
            .filter(ServiceDomain::authentik_id.is_null());
        let slug = authentik::guard_slug(&domain.hostname);
        // Together, so a sign-in taken away at this moment is either seen here or takes this away too.
        let taken = db::transaction(async |_| {
            if !self.still_has(&Subject::Guard(Box::new(domain.clone()))).await? {
                return Ok(0);
            }
            update!(free {
                authentik_id: Some(authentik.id),
                guarded: true,
                guard_slug: Some(slug.clone()),
                open_until: guards::open_until(&domain),
            })
            .await
        })
        .await
        .map_err(said)?;
        if taken == 0 {
            return Err("Its sign-in was changed meanwhile.".into());
        }
        domain.refresh().await.map_err(said)?;

        let group = match authentik::connect_guard(hub, &domain, authentik).await {
            Ok(group) => group,
            Err(error) => {
                // It goes back to what it was, which is closed when a guard without an Authentik was.
                let ours = ServiceDomain::query()
                    .filter(ServiceDomain::id.eq(domain.id))
                    .filter(ServiceDomain::authentik_id.eq(Some(authentik.id)));
                update!(ours {
                    authentik_id: None,
                    guarded: was_guarded,
                    guard_slug: None,
                    open_until: None::<Timestamp>,
                })
                .await
                .map_err(said)?;
                proxies::sync_affected(hub, domain.proxy_id)
                    .await
                    .map_err(said)?
                    .map_err(|problem| format!("{error} The proxy may keep the domain closed: {problem}"))?;
                return Err(error);
            }
        };

        serve_guard(hub, authentik, domain, group).await
    }
}

const DISCONNECTED: &str = "It was disconnected meanwhile.";

enum Wired {
    /// `record` wrote down how it went.
    Recorded,
    Panel {
        group: AccessGroup,
        address: String,
        /// What is left to do.
        left: Option<String>,
    },
}

fn said(error: laravel::Error) -> String {
    error.to_string()
}

/// Claims one target. Answers with the state it had, or `None` when somebody else is wiring it.
async fn claim(
    subject: &Subject,
    authentik: &Service,
    runner: &str,
    limited: bool,
) -> laravel::Result<Option<Option<WiringState>>> {
    let target = subject.target();
    let row = match SsoWiring::of(&target).await? {
        Some(row) => row,
        None => {
            let created = create!(SsoWiring {
                target: &target,
                authentik_id: authentik.id,
                service_id: subject.service_id(),
                service_domain_id: subject.domain_id(),
                state: WiringState::Queued,
                limited,
                runner: Some(runner),
                heartbeat_at: laravel::now(),
            })
            .await;
            return match created {
                Ok(_) => Ok(Some(None)),
                Err(error) if db::is_unique_violation(&error) => Ok(None),
                Err(error) => Err(error),
            };
        }
    };
    if row.is_running() {
        return Ok(None);
    }

    let taken = update!(as_seen(&row) {
        authentik_id: authentik.id,
        state: WiringState::Queued,
        limited: row.limited || limited,
        runner: Some(runner),
        heartbeat_at: laravel::now(),
    })
    .await?;

    Ok((taken == 1).then_some(Some(row.state)))
}

/// Writes down how connecting an app or a domain went, whoever did it: a run, a deploy or
/// somebody on its page. One that was disconnected meanwhile keeps its row.
pub async fn record(subject: &Subject, authentik: &ReadyAuthentik, outcome: &Result<Option<AccessGroup>, String>) {
    record_as(WiringState::Wired, subject, authentik, outcome).await;
}

/// The same for a domain that Authentik took. When its proxy doesn't ask for the sign-in yet, the
/// row has failed without a `problem`: `guards::standing` knows it, and when it is over.
pub async fn record_guard(
    domain: &ServiceDomain,
    authentik: &ReadyAuthentik,
    group: Option<AccessGroup>,
    served: bool,
) {
    let state = match served {
        true => WiringState::Wired,
        false => WiringState::Failed,
    };
    record_as(state, &Subject::Guard(Box::new(domain.clone())), authentik, &Ok(group)).await;
}

/// `connected` is the state of one that Authentik took.
async fn record_as(
    connected: WiringState,
    subject: &Subject,
    authentik: &ReadyAuthentik,
    outcome: &Result<Option<AccessGroup>, String>,
) {
    if let Err(error) = try_record(connected, subject, authentik, outcome).await {
        tracing::warn!(%error, what = %subject.target(), "couldn't record a sign-in through Authentik");
    }
}

async fn try_record(
    connected: WiringState,
    subject: &Subject,
    authentik: &ReadyAuthentik,
    outcome: &Result<Option<AccessGroup>, String>,
) -> laravel::Result<()> {
    if subject.connected_to().await? != Some(authentik.id) {
        return Ok(());
    }
    let mut row = row_of(subject, authentik).await?;
    match outcome {
        Ok(group) => {
            update!(row {
                authentik_id: authentik.id,
                state: connected,
                group_name: group.as_ref().map(|group| group.name.clone()),
                group_uuid: group.as_ref().map(|group| group.uuid.clone()),
                limited: row.limited || group.is_some(),
                problem: None,
                wired_at: laravel::now(),
                runner: None,
                heartbeat_at: None,
            })
            .await
        }
        Err(problem) => {
            update!(row {
                authentik_id: authentik.id,
                state: WiringState::Failed,
                problem: Some(problem.clone()),
                runner: None,
                heartbeat_at: None,
            })
            .await
        }
    }
}

/// Whether only a group may sign in to it, or is to from now on. What was connected before the hub
/// made groups stays open to everybody until somebody asks for the limit: they'd be shut out.
pub async fn is_limited(subject: &Subject) -> laravel::Result<bool> {
    Ok(SsoWiring::of(&subject.target())
        .await?
        .is_some_and(|row| row.limited || row.group_name.is_some()))
}

/// The subject's row, made if there is none.
async fn row_of(subject: &Subject, authentik: &Service) -> laravel::Result<SsoWiring> {
    let target = subject.target();
    if let Some(row) = SsoWiring::of(&target).await? {
        return Ok(row);
    }
    let created = create!(SsoWiring {
        target: &target,
        authentik_id: authentik.id,
        service_id: subject.service_id(),
        service_domain_id: subject.domain_id(),
        state: WiringState::Off,
    })
    .await;

    match created {
        Err(error) if db::is_unique_violation(&error) => SsoWiring::of(&target).await?.ok_or(error),
        created => created,
    }
}

/// An app got its new credentials, and its next deploy connects it.
pub async fn waits_for_deploy(client: &Service, authentik: &ReadyAuthentik) -> laravel::Result<()> {
    let mut row = row_of(&Subject::App(Box::new(client.clone())), authentik).await?;
    if row.is_running() {
        return Ok(());
    }

    update!(row {
        authentik_id: authentik.id,
        state: WiringState::Wiring,
        limited: true,
        problem: None,
        runner: None,
        heartbeat_at: None,
    })
    .await
}

/// Somebody disconnected it, so nothing but asking for it connects it again. A row that never was
/// has nothing to remember.
pub async fn turned_off(subject: &Subject) -> laravel::Result<()> {
    update!(SsoWiring::query().filter(SsoWiring::target.eq(subject.target())) {
        state: WiringState::Off,
        problem: None,
        runner: None,
        heartbeat_at: None,
    })
    .await
    .map(drop)
}

/// Has the proxy ask Authentik once that answers for the domain. Only then is the domain wired;
/// one that isn't served yet is as soon as the hub, which goes on trying, got there.
async fn serve_guard(
    hub: &Hub,
    authentik: &ReadyAuthentik,
    domain: ServiceDomain,
    group: Option<AccessGroup>,
) -> Result<Wired, String> {
    let served = guards::serve(hub, &domain, authentik).await.map_err(said)?;
    record_guard(&domain, authentik, group, served.is_ok()).await;

    served.map(|()| Wired::Recorded)
}

/// The issuer and the address people are sent back to, one line each. Both are part of what
/// Authentik and the hub agreed on. `Err` says why the hub can't sign in there.
async fn panel_address(authentik: &Service) -> laravel::Result<Result<String, String>> {
    let Some(root) = sign_in_address(authentik).await? else {
        return Ok(Err(format!(
            "The hub signs in over https only, and {} has no https address. Give it a domain on its service page, \
             deploy it, then wire this again.",
            authentik.name
        )));
    };

    Ok(Ok(format!(
        "{root}application/o/{}/\n{}",
        authentik::PANEL_SLUG,
        oidc::redirect_uri()
    )))
}

fn issuer_in(address: &str) -> &str {
    address.lines().next().unwrap_or_default()
}

/// Where a browser and the hub both reach Authentik: its own address when that is https, else one
/// of its names, the ones most devices know first.
async fn sign_in_address(authentik: &Service) -> laravel::Result<Option<String>> {
    if let Some(root) = authentik::root_url(authentik)
        && (root.starts_with("https://") || is_loopback(&root))
    {
        return Ok(Some(root));
    }
    let domains = ServiceDomain::query()
        .filter(ServiceDomain::service_id.eq(authentik.id))
        .filter(ServiceDomain::protocol.eq("http"))
        .order_by(ServiceDomain::id.asc())
        .get()
        .await?;

    Ok(["public", "lan", "internal"].iter().find_map(|scope| {
        domains
            .iter()
            .find(|domain| domain.scope == *scope)
            .map(|domain| format!("https://{}/", domain.hostname))
    }))
}

fn is_loopback(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|url| match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Domain(name)) => name == "localhost",
        _ => false,
    })
}

/// Waits until Authentik answers the hub at its address with keys the hub can check.
async fn answers(issuer: &str, access: &oidc::Access) -> Result<(), String> {
    let patience = match laravel::config().app.env {
        Environment::Testing => Duration::ZERO,
        _ => ADDRESS_PATIENCE,
    };
    let deadline = tokio::time::Instant::now() + patience;
    loop {
        let error = match oidc::probe(issuer, access.clone()).await {
            Ok(_) => return Ok(()),
            Err(error) => error,
        };
        let may_pass = matches!(
            error,
            oidc::Error::Unreachable { .. } | oidc::Error::Slow(_) | oidc::Error::Status { .. }
        );
        if !may_pass || tokio::time::Instant::now() >= deadline {
            return Err(format!(
                "Authentik knows the hub, but the hub can't sign in there. {error}"
            ));
        }
        task::sleep(ADDRESS_POLL).await;
    }
}

/// Links the hub account that ran the setup to the admin it made. Those two are the same person,
/// and the subject is Authentik's own id of that admin, never a name or an email. Answers what
/// keeps it from that.
async fn link_admin(provider: &SsoProvider, authentik: &ReadyAuthentik) -> laravel::Result<Option<String>> {
    let subject = authentik.admin_uuid();
    let setup = AuthentikSetup::of(authentik).await?;
    let linked = SsoIdentity::of_subject(provider, subject).await?;
    let Some(user_id) = setup.user_id else {
        return Ok(linked.is_none().then(|| {
            "The hub doesn't know whose account ran the setup, so it linked nobody. Link yours in Settings, Sign-in."
                .into()
        }));
    };
    if let Some(linked) = linked {
        return Ok((linked.user_id != user_id)
            .then(|| "Authentik's admin is linked to another hub account than the one that ran the setup.".into()));
    }
    let taken = SsoIdentity::query()
        .filter(SsoIdentity::user_id.eq(user_id))
        .filter(SsoIdentity::sso_provider_id.eq(provider.id))
        .exists()
        .await?;
    if taken {
        return Ok(Some(
            "The account that ran the setup is linked to someone else in Authentik already. Remove that link in \
             Settings, Sign-in, then wire this again."
                .into(),
        ));
    }

    create!(SsoIdentity {
        user_id,
        sso_provider_id: provider.id,
        subject,
        linked_at: laravel::now().timestamp(),
    })
    .await?;
    tracing::info!(user = user_id, "linked the account that set up Authentik");

    Ok(None)
}

/// The hub's own Authentik behind this provider, by the name one of the hub's proxies serves it
/// on. `None` for every other provider.
pub async fn own_host(provider: &SsoProvider) -> laravel::Result<Option<OwnHost>> {
    let row = SsoWiring::query()
        .filter(SsoWiring::target.eq(PANEL))
        .filter(SsoWiring::sso_provider_id.eq(provider.id))
        .first()
        .await?;
    let host = url::Url::parse(&provider.issuer)
        .ok()
        .and_then(|issuer| issuer.host_str().map(str::to_owned));
    let (Some(row), Some(name)) = (row, host) else {
        return Ok(None);
    };
    let domain = ServiceDomain::query()
        .filter(ServiceDomain::service_id.eq(row.authentik_id))
        .filter(ServiceDomain::protocol.eq("http"))
        .filter(ServiceDomain::hostname.eq(&name))
        .first()
        .await?;
    let Some(domain) = domain else {
        return Ok(None);
    };
    let proxy = Proxy::find_or_fail(domain.proxy_id).await?;
    let on_wireguard = Server::find_or_fail(proxy.server_id).await?.wireguard_ip();
    let addresses = match domain.scope.as_str() {
        "internal" => vec![on_wireguard],
        "lan" => vec![proxy.lan_ip()],
        _ => vec![proxy.lan_ip(), on_wireguard],
    };
    let authority = match certificates::is_local_name(&name) {
        true => Some(certificates::authority().await?.cert_pem),
        false => None,
    };

    Ok(Some(OwnHost {
        name,
        addresses: addresses.into_iter().flatten().map(IpAddr::V4).collect(),
        authority,
    }))
}

/// Whether the hub has a sign-in provider that rests on its client in Authentik.
pub async fn panel_is_connected() -> laravel::Result<bool> {
    Ok(Subject::Panel.connected_to().await?.is_some())
}

/// Takes the hub's own sign-in through Authentik away again. Refused while it is the only way in.
pub async fn disconnect_panel(hub: &Hub, row: &SsoWiring) -> laravel::Result<Result<(), String>> {
    let refused = db::transaction(async |_| {
        SsoProvider::take_turn().await?;
        let Some(now) = SsoWiring::find(row.id).await? else {
            return Ok(None);
        };
        if now.is_running() {
            return Ok(Some("The hub is being wired right now. Try again when that's done."));
        }
        if let Some(id) = now.sso_provider_id
            && let Some(provider) = SsoProvider::find(id).await?
        {
            if provider.required_since.is_some() {
                return Ok(Some(
                    "Password logins are off, so this is the way in. Allow passwords in Settings, Sign-in, first.",
                ));
            }
            provider.delete().await?;
        }

        Ok(None)
    })
    .await?;
    if let Some(reason) = refused {
        return Ok(Err(reason.into()));
    }

    turned_off(&Subject::Panel).await?;
    forget_panel_later(hub, row.authentik_id)?;

    Ok(Ok(()))
}

/// Takes the hub's own sign-in provider along when `service`, its Authentik, is about to be removed.
/// The accounts linked to it mean nothing to the next Authentik, not even one at the same address.
/// One that is on keeps its Authentik from being removed, so this is one that somebody turned off.
pub async fn removing(service: &Service) -> laravel::Result<()> {
    db::transaction(async |_| {
        SsoProvider::take_turn().await?;
        let row = SsoWiring::of(PANEL).await?.filter(|row| row.authentik_id == service.id);
        let Some((id, address)) = row.and_then(|row| Some((row.sso_provider_id?, row.address?))) else {
            return Ok(());
        };
        match SsoProvider::find(id).await? {
            // Unless somebody pointed it elsewhere since.
            Some(provider) if !provider.enabled && provider.issuer == issuer_in(&address) => provider.delete().await,
            _ => Ok(()),
        }
    })
    .await
}

/// A sign-in provider was removed in the settings. If it was the hub's own, Authentik forgets the
/// hub too.
pub async fn provider_removed(hub: &Hub) -> laravel::Result<()> {
    let Some(row) = SsoWiring::of(PANEL).await? else {
        return Ok(());
    };
    if row.sso_provider_id.is_some() || row.state == WiringState::Off || row.is_running() {
        return Ok(());
    }

    turned_off(&Subject::Panel).await?;
    forget_panel_later(hub, row.authentik_id)
}

fn forget_panel_later(hub: &Hub, authentik_id: u64) -> laravel::Result<()> {
    let hub = hub.clone();
    task::background(async move {
        if let Some(authentik) = Service::find(authentik_id).await?
            && let Err(error) = authentik::forget_panel(&hub, &authentik).await
        {
            tracing::warn!(%error, "couldn't remove the hub from Authentik");
        }
        Ok(())
    })?;

    Ok(())
}
