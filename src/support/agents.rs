//! T3 Code on every server. Each one is an ordinary service in the `AI` project, published on
//! the server's WireGuard address and served over HTTPS on its `.internal` name. One instance
//! is the main one, the only one a person opens; the hub links it to every other instance with
//! T3 Code's own linked environments (`t3 environment link`), so agents on the main one carry
//! work on to every server. Setting up installs it everywhere and keeps the links alive.
//!
//! T3 Code sends a link's pairing code and token only over HTTPS (or loopback or Tailscale),
//! which is why the links use the `.internal` names and every instance trusts the hub's
//! authority.

use std::time::Duration;

use hub_ops::Containers;
use laravel::db;
use laravel::model::{create, update};
use laravel::task;
use serde::Deserialize;

use crate::config::backups::DEFAULTS;
use crate::config::hub::Hub;
use tokio::sync::Mutex;

use crate::models::{
    AgentInstance, AppInstall, Deployment, InstallRole, Project, Proxy, Server, Service, ServiceDomain,
};
use crate::support::backup_removals::{self, Stored};
use crate::support::catalog::{self, T3_CODE as APP};
use crate::support::deploys::{self, Action};
use crate::support::{certificates, harnesses, proxies};

pub const PROJECT: &str = "AI";

const COMPOSE_SERVICE: &str = "t3";
const READY_TIMEOUT: Duration = Duration::from_secs(20 * 60);
const READY_POLL: Duration = Duration::from_secs(10);
const REMOVAL_TIMEOUT: Duration = Duration::from_secs(20 * 60);
const REMOVAL_POLL: Duration = Duration::from_secs(2);

/// Every finished deploy pairs, so setting up several servers at once would otherwise link
/// the same instance twice.
static PAIRING: Mutex<()> = Mutex::const_new(());

/// The links go over `.internal` names, which need a proxy somewhere. Installs one on the gateway
/// when the hub has none, and says how that went.
pub async fn ensure_proxy(hub: &Hub) -> laravel::Result<Option<String>> {
    if Proxy::query().exists().await? {
        return Ok(None);
    }
    let mut servers = Server::query().order_by(Server::name.asc()).get().await?;
    servers.retain(|server| server.wireguard_ip().is_some());
    let Some(server) = servers.iter().find(|server| server.wg_gateway).or(servers.first()) else {
        return Ok(None);
    };

    Ok(Some(match proxies::install(hub, server, None).await? {
        Ok(_) => format!("Installed a proxy on {} for the .internal names.", server.name),
        Err(error) => error,
    }))
}

/// Once T3 Code is set up, a server that joins the network gets it too.
pub async fn joined(hub: &Hub, server: &Server) -> laravel::Result<Option<String>> {
    if !AgentInstance::query().exists().await? || AgentInstance::for_server(server).await?.is_some() {
        return Ok(None);
    }

    Ok(Some(match install(hub, server).await? {
        Ok(_) => format!(
            "Installing T3 Code on {}; it links to the main instance once it starts.",
            server.name
        ),
        Err(error) => error,
    }))
}

/// Installs T3 Code on a server and starts its first deploy. The first instance becomes the
/// main one. `Err` explains why the server can't take it.
pub async fn install(hub: &Hub, server: &Server) -> laravel::Result<Result<AgentInstance, String>> {
    if !is_version(&hub.t3_version) {
        return Ok(Err(format!("HUB_T3_VERSION `{}` is not a version.", hub.t3_version)));
    }
    if AgentInstance::for_server(server).await?.is_some() {
        return Ok(Err(format!("{} already has T3 Code.", server.name)));
    }
    if let Some(reason) = catalog::unfit(&APP, Some(server)) {
        return Ok(Err(reason));
    }

    let authority = certificates::authority().await?;
    let own = format!(
        "IMAGE={}\nT3_VERSION={}\nHUB_CA={}\n",
        hub.t3_image,
        hub.t3_version,
        hex::encode(&authority.cert_pem)
    );
    let chosen = chosen_harnesses().await?;

    let name = format!("T3 Code {}", server.name);
    let turn = catalog::next_install().await;
    let created = db::transaction_with_attempts(catalog::INSTALL_ATTEMPTS, async |_| {
        catalog::take_turn().await?;
        let placement = match catalog::place(&APP, server.placement(), Some(server), None).await? {
            Ok(placement) => placement,
            Err(reason) => return Ok(Err(reason)),
        };
        let env = catalog::with_variables(&(APP.env(&placement) + &own), &harnesses::variables(&chosen));
        let project = project().await?;
        let backups = Service::backups_for(&project);
        let service = create!(Service {
            project: &project,
            server_id: server.placement(),
            name: &name,
            app_name: Service::app_name_for(&name),
            compose: APP.compose,
            env: Some(env),
            backup_enabled: backups.backup_enabled,
            backup_enabled_at: backups.backup_enabled_at,
            backup_schedule: backups.backup_schedule,
            backup_hour: backups.backup_hour,
            backup_keep: backups.backup_keep,
        })
        .await?;
        let main = AgentInstance::main_one().await?.is_none();
        let instance = create!(AgentInstance {
            server: server,
            service: &service,
            main,
        })
        .await?;
        create!(AppInstall {
            service: &service,
            app_key: APP.key,
            role: InstallRole::Instance,
        })
        .await?;

        Ok(Ok((service, instance)))
    })
    .await;
    drop(turn);
    let created = match created {
        // Another request put it there since the check above...
        Err(error) if db::is_unique_violation(&error) => {
            return Ok(Err(format!("{} already has T3 Code.", server.name)));
        }
        created => created?,
    };
    let (service, instance) = match created {
        Ok(created) => created,
        Err(reason) => return Ok(Err(reason)),
    };

    deploys::start(&service, Action::Deploy, hub.clone()).await?;

    Ok(Ok(instance))
}

/// Takes T3 Code off a server. When it was the main instance, the oldest one left takes over once
/// it is gone; a removal that fails leaves the main one, with everybody's sessions, in place.
/// `Err` says why it can't be done now.
pub async fn uninstall(
    hub: &Hub,
    server: &Server,
    removal: Removal,
    with_backups: bool,
) -> laravel::Result<Result<(), String>> {
    let Some(instance) = AgentInstance::for_server(server).await? else {
        return Ok(Err(format!("{} has no T3 Code.", server.name)));
    };
    let service = Service::find_or_fail(instance.service_id).await?;
    if removal != Removal::Forget && deploys::busy(&service).await? {
        return Ok(Err(format!(
            "T3 Code on {} is busy with another operation. Wait for it to finish.",
            server.name
        )));
    }

    let address = link_address(&service).await?;
    // Read now, because their rows go with the service.
    let stored = match with_backups {
        true => Some(Stored::of(&service).await?),
        false => None,
    };
    let gone = service.clone();
    let removing = match removal {
        Removal::Forget => {
            proxies::detach(hub, &service).await?;
            service.delete().await?;
            main_or_oldest().await?;
            None
        }
        Removal::Containers { volumes } => {
            Some(deploys::start(&service, Action::Remove { volumes }, hub.clone()).await?)
        }
    };

    backup_removals::follow(&gone, removing.as_ref(), stored).await?;

    let hub = hub.clone();
    task::background(async move {
        if let Some(removing) = removing
            && !succeeds(&removing).await?
        {
            return Ok(());
        }
        if let Some(address) = address {
            unlink(&hub, &address).await?;
        }
        pair(&hub).await
    })?;

    Ok(Ok(()))
}

/// Waits for a removal to end. Its own row goes with the service it removed.
async fn succeeds(removal: &Deployment) -> laravel::Result<bool> {
    let deadline = tokio::time::Instant::now() + REMOVAL_TIMEOUT;
    while tokio::time::Instant::now() < deadline {
        match Deployment::find(removal.id).await? {
            None => return Ok(true),
            Some(removal) if removal.status == "failed" => return Ok(false),
            Some(_) => tokio::time::sleep(REMOVAL_POLL).await,
        }
    }

    Ok(false)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removal {
    Containers {
        /// Its sign-ins, sessions and workspace too.
        volumes: bool,
    },
    /// Only the hub's record goes; nothing on the server is touched.
    Forget,
}

/// Takes an instance that was removed off the main instance's list. When that isn't answering,
/// the link stays there as unreachable.
async fn unlink(hub: &Hub, address: &str) -> laravel::Result<()> {
    let _running = PAIRING.lock().await;
    let Some(main) = AgentInstance::main_one().await? else {
        return Ok(());
    };
    let service = Service::find_or_fail(main.service_id).await?;
    let containers = deploys::containers(&service, hub).await?;
    let container = container(&service);
    let Ok(output) = containers
        .exec_in(&container, &["t3", "environment", "list", "--json"])
        .await
    else {
        return Ok(());
    };
    let linked: Vec<Linked> = parse(&output).unwrap_or_default();
    let gone = linked
        .iter()
        .find(|environment| environment.urls.iter().any(|url| url == address));
    if let Some(id) = gone.and_then(|environment| environment.id.as_deref())
        && let Err(error) = containers
            .exec_in(&container, &["t3", "environment", "unlink", id])
            .await
    {
        tracing::warn!(%error, "couldn't unlink a removed T3 Code instance");
    }

    Ok(())
}

/// Brings a T3 Code instance up to date before its deploy. Its Compose file is the hub's, so
/// it follows the hub's. And T3 Code runs agents with a shell, so it listens only on its
/// machine's WireGuard address, on the hub's own machine too, where other catalog apps take
/// every interface; instances installed before that move there.
pub async fn keep_current(service: &mut Service) -> laravel::Result<()> {
    let Some((compose, env)) = current(service).await? else {
        return Ok(());
    };
    if service.compose != compose || service.env.as_deref() != Some(&env) {
        update!(service {
            compose,
            env: Some(env),
        })
        .await?;
    }

    Ok(())
}

/// The file and the variables `keep_current` gives an instance. `None` for any other service.
pub async fn current(service: &Service) -> laravel::Result<Option<(String, String)>> {
    if !AgentInstance::query()
        .filter(AgentInstance::service_id.eq(service.id))
        .exists()
        .await?
    {
        return Ok(None);
    }
    let env = service.env.as_deref().cloned().unwrap_or_default();
    let chosen = match service.variables().get(harnesses::VARIABLE) {
        Some(value) => harnesses::parse(value),
        None => harnesses::DEFAULT.to_vec(),
    };
    let env = catalog::with_variables(&env, &harnesses::variables(&chosen));
    let machine = Server::machine(service.server_id).await?;
    let env = match machine.as_ref().and_then(Server::wireguard_ip) {
        Some(ip) => bound_to(&env, &ip.to_string()),
        None => env,
    };

    Ok(Some((APP.compose.to_owned(), env)))
}

/// Gives every instance the harnesses in `value` and redeploys it. Returns how many there are.
pub async fn choose_harnesses(hub: &Hub, value: &str) -> laravel::Result<usize> {
    let chosen = harnesses::parse(value).join(" ");
    let instances = AgentInstance::query().get().await?;
    for instance in &instances {
        let mut service = Service::find_or_fail(instance.service_id).await?;
        let env = service.env.as_deref().cloned().unwrap_or_default();
        let env = catalog::with_variables(&env, &[(harnesses::VARIABLE, chosen.clone())].into());
        update!(service { env: Some(env) }).await?;
        deploys::start(&service, Action::Deploy, hub.clone()).await?;
    }

    Ok(instances.len())
}

/// The harnesses the main instance has, which a new instance starts with.
pub async fn chosen_harnesses() -> laravel::Result<Vec<&'static str>> {
    let Some(main) = AgentInstance::main_one().await? else {
        return Ok(harnesses::DEFAULT.to_vec());
    };
    let service = Service::find_or_fail(main.service_id).await?;

    Ok(match service.variables().get(harnesses::VARIABLE) {
        Some(value) => harnesses::parse(value),
        None => harnesses::DEFAULT.to_vec(),
    })
}

fn bound_to(env: &str, ip: &str) -> String {
    env.lines()
        .map(|line| match line.split_once('=') {
            Some(("BIND_IP", _)) => format!("BIND_IP={ip}\n"),
            _ => format!("{line}\n"),
        })
        .collect()
}

fn is_version(version: &str) -> bool {
    !version.is_empty()
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
}

async fn project() -> laravel::Result<Project> {
    match Project::query().filter(Project::name.eq(PROJECT)).first().await? {
        Some(project) => Ok(project),
        None => {
            create!(Project {
                name: PROJECT,
                backup_enabled: DEFAULTS.enabled,
                backup_schedule: DEFAULTS.schedule,
                backup_hour: DEFAULTS.hour,
                backup_keep: DEFAULTS.keep,
            })
            .await
        }
    }
}

pub fn container(service: &Service) -> String {
    format!("{}-{COMPOSE_SERVICE}", service.app_name)
}

/// Where a browser opens the instance: a public or LAN domain if it has one, otherwise its
/// WireGuard-only name.
pub async fn browser_address(service: &Service) -> laravel::Result<Option<String>> {
    address(service, &["public", "lan", "internal"]).await
}

/// Where the main instance reaches this one: over WireGuard when it can, by the name that stays.
pub async fn link_address(service: &Service) -> laravel::Result<Option<String>> {
    address(service, &["internal", "public"]).await
}

async fn address(service: &Service, scopes: &[&str]) -> laravel::Result<Option<String>> {
    let domains = ServiceDomain::query()
        .filter(ServiceDomain::service_id.eq(service.id))
        .filter(ServiceDomain::protocol.eq("http"))
        .order_by(ServiceDomain::managed.desc())
        .order_by(ServiceDomain::id.asc())
        .get()
        .await?;

    Ok(scopes.iter().find_map(|scope| {
        domains
            .iter()
            .find(|domain| domain.scope == *scope)
            .map(|domain| format!("https://{}", domain.hostname))
    }))
}

/// A one-time link that signs this browser in to the instance. Pairing links last five minutes.
pub async fn sign_in_link(hub: &Hub, service: &Service) -> laravel::Result<Result<String, String>> {
    let Some(base) = browser_address(service).await? else {
        return Ok(Err(
            "It has no HTTPS address yet. Add a proxy on the Proxies page, then deploy it again.".into(),
        ));
    };
    let containers = deploys::containers(service, hub).await?;
    let issued = containers
        .exec_in(
            &container(service),
            &[
                "t3",
                "auth",
                "pairing",
                "create",
                "--ttl",
                "5m",
                "--label",
                "Rizzy Hub",
                "--base-url",
                &base,
                "--json",
            ],
        )
        .await;

    Ok(match issued {
        Ok(output) => parse::<Issued>(&output)
            .and_then(|issued| issued.pair_url)
            .ok_or_else(|| "T3 Code answered without a pairing link.".to_owned()),
        Err(error) => Err(format!("T3 Code isn't answering yet: {error}")),
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Issued {
    credential: String,
    pair_url: Option<String>,
}

#[derive(Deserialize)]
struct Linked {
    #[serde(rename = "environmentId", default)]
    id: Option<String>,
    urls: Vec<String>,
    status: String,
    #[serde(rename = "lastError")]
    last_error: Option<String>,
}

/// The JSON a `t3 ... --json` command printed, past anything the launcher printed first.
fn parse<T: for<'de> Deserialize<'de>>(output: &str) -> Option<T> {
    let start = output.find(['{', '['])?;
    serde_json::from_str(output[start..].trim()).ok()
}

/// Runs after a successful deploy. When the service is T3 Code, waits until it answers, then
/// links the main instance to the others.
pub async fn deployed(hub: &Hub, service: &Service) -> laravel::Result<Option<String>> {
    if !AgentInstance::query()
        .filter(AgentInstance::service_id.eq(service.id))
        .exists()
        .await?
    {
        return Ok(None);
    }
    let containers = deploys::containers(service, hub).await?;
    if let Err(error) = wait_ready(&containers, &container(service)).await {
        return Ok(Some(format!("! T3 Code: {error}")));
    }
    // Inside a container the machine name is the container's id; name it after its server.
    if let Some(server) = Server::machine(service.server_id).await? {
        let _ = containers
            .exec_in(&container(service), &["t3", "environment", "name", &server.name])
            .await;
    }
    pair(hub).await?;

    Ok(Some("✓ T3 Code answers; linking instances ran.".into()))
}

/// Runs `pair` in the background, for handlers.
pub fn pair_later(hub: Hub) -> laravel::Result<()> {
    task::background(async move { pair(&hub).await })?;

    Ok(())
}

/// Links the main instance to every other instance it isn't linked to yet, and records how
/// each one went.
pub async fn pair(hub: &Hub) -> laravel::Result<()> {
    let _running = PAIRING.lock().await;
    let Some(mut main) = main_or_oldest().await? else {
        return Ok(());
    };
    let main_service = Service::find_or_fail(main.service_id).await?;
    let main_containers = deploys::containers(&main_service, hub).await?;
    let main_container = container(&main_service);
    let mut others = Vec::new();
    for other in AgentInstance::query()
        .filter(AgentInstance::id.ne(main.id))
        .get()
        .await?
    {
        if !deploys::being_removed(&Service::find_or_fail(other.service_id).await?).await? {
            others.push(other);
        }
    }

    // An instance deployed before any proxy was in reach has no `.internal` name yet.
    for other in &others {
        let service = Service::find_or_fail(other.service_id).await?;
        if service.status == "running" && link_address(&service).await?.is_none() {
            let _ = proxies::ensure_internal(hub, &service).await;
        }
    }

    let hosts = proxies::internal_hosts().await?;

    // Containers resolve the `.internal` names from their deploy; names that appeared since
    // are added to the running main instance too.
    for other in &others {
        let service = Service::find_or_fail(other.service_id).await?;
        if let Some(url) = link_address(&service).await?
            && let Some(host) = url.strip_prefix("https://")
            && let Some((ip, _)) = hosts.iter().find(|(_, name)| name == host)
        {
            let ip = ip.to_string();
            let _ = main_containers
                .exec_in(
                    &main_container,
                    &[
                        "sh",
                        "-c",
                        "grep -q \" $1\\$\" /etc/hosts || echo \"$0 $1\" >> /etc/hosts",
                        &ip,
                        host,
                    ],
                )
                .await;
        }
    }

    let linked: Vec<Linked> = match main_containers
        .exec_in(&main_container, &["t3", "environment", "list", "--json"])
        .await
    {
        Ok(output) => parse(&output).unwrap_or_default(),
        Err(error) => {
            record(&mut main, format!("The main instance isn't answering: {error}")).await?;
            return Ok(());
        }
    };

    let mut done = 0;
    for mut other in others.iter().cloned() {
        let service = Service::find_or_fail(other.service_id).await?;
        let outcome = link(hub, &main_containers, &main_container, &service, &linked).await?;
        if outcome.is_ok() {
            done += 1;
        }
        record(&mut other, outcome.unwrap_or_else(|error| error)).await?;
    }

    let summary = match others.len() {
        0 => "Main instance. Install T3 Code on another server to link it here.".to_owned(),
        total => format!("Main instance, linked to {done} of {total}."),
    };
    record(&mut main, summary).await
}

async fn link(
    hub: &Hub,
    main: &Containers,
    main_container: &str,
    service: &Service,
    linked: &[Linked],
) -> laravel::Result<Result<String, String>> {
    let Some(url) = link_address(service).await? else {
        return Ok(Err(
            "No HTTPS name yet: it needs a running proxy. Linking retries every hour.".into(),
        ));
    };
    if let Some(existing) = linked.iter().find(|l| l.urls.contains(&url)) {
        return Ok(match existing.status.as_str() {
            "reachable" => Ok("Linked to the main instance.".into()),
            _ => Err(format!(
                "Linked, but the main instance can't reach it now{}",
                existing
                    .last_error
                    .as_deref()
                    .map(|e| format!(": {e}"))
                    .unwrap_or_else(|| ".".into())
            )),
        });
    }

    let containers = deploys::containers(service, hub).await?;
    let code = match containers
        .exec_in(
            &container(service),
            &[
                "t3",
                "auth",
                "pairing",
                "create",
                "--ttl",
                "10m",
                "--label",
                "Rizzy Hub link",
                "--json",
            ],
        )
        .await
    {
        Ok(output) => match parse::<Issued>(&output) {
            Some(issued) => issued.credential,
            None => return Ok(Err("It answered without a pairing code.".into())),
        },
        Err(error) => return Ok(Err(format!("It isn't answering: {error}"))),
    };

    Ok(main
        .exec_in(
            main_container,
            &[
                "t3",
                "environment",
                "link",
                &url,
                "--pairing-code",
                &code,
                "--access",
                "full-access",
            ],
        )
        .await
        .map(|_| "Linked to the main instance.".to_owned())
        .map_err(|error| format!("Linking failed: {error}")))
}

/// The main instance; when it was removed, the oldest remaining one takes over.
pub async fn main_or_oldest() -> laravel::Result<Option<AgentInstance>> {
    if let Some(main) = AgentInstance::main_one().await? {
        return Ok(Some(main));
    }
    let Some(mut oldest) = AgentInstance::query().order_by(AgentInstance::id.asc()).first().await? else {
        return Ok(None);
    };
    update!(oldest { main: true }).await?;

    Ok(Some(oldest))
}

async fn record(instance: &mut AgentInstance, pairing: String) -> laravel::Result<()> {
    update!(instance {
        pairing: Some(pairing),
        paired_at: laravel::now(),
    })
    .await
}

/// Waits until T3 Code answers on its port inside the container. The first start installs it
/// and downloads its runtime, which takes a few minutes.
async fn wait_ready(containers: &Containers, container: &str) -> Result<(), String> {
    let probe =
        "fetch('http://127.0.0.1:3773/').then(r => process.exit(r.status < 500 ? 0 : 1), () => process.exit(1))";
    let deadline = tokio::time::Instant::now() + READY_TIMEOUT;
    loop {
        if containers.exec_in(container, &["node", "-e", probe]).await.is_ok() {
            return Ok(());
        }
        if tokio::time::Instant::now() >= deadline {
            return Err("it didn't answer within 20 minutes. Check its logs.".into());
        }
        tokio::time::sleep(READY_POLL).await;
    }
}

#[cfg(test)]
mod tests {
    use hub_ops::Stack;

    use super::*;
    use crate::models::parse_env;
    use crate::support::catalog::Placement;

    #[test]
    fn the_compose_file_parses_bound_to_wireguard() {
        let placement = Placement {
            bind_ip: "10.213.7.3".into(),
            web_port: 3773,
            extra_ports: Vec::new(),
            url: "http://10.213.7.3:3773/".into(),
            hub_host: "hub.example.com".into(),
        };
        let mut env = APP.env(&placement);
        env.push_str("IMAGE=docker.io/library/node:22-bookworm\nT3_VERSION=0.1.16\nHUB_CA=2d2d\n");
        let stack = Stack::parse("t3-code-abc123", APP.compose, &parse_env(&env)).unwrap();

        assert!(stack.warnings.is_empty(), "{:?}", stack.warnings);
        let t3 = &stack.services[0];
        assert_eq!(t3.ports, ["10.213.7.3:3773:3773"]);
        assert!(t3.command[2].contains("t3@0.1.16"));
        assert!(t3.env.contains(&("HUB_CA".into(), "2d2d".into())));
        assert_eq!(stack.backed_up_volumes().len(), 2);
    }

    #[test]
    fn json_is_read_past_launcher_output() {
        let issued: Issued =
            parse("t3: downloading\n{\"credential\":\"AB12\",\"pairUrl\":\"https://x/pair#token=AB12\"}\n").unwrap();
        assert_eq!(issued.credential, "AB12");
        assert_eq!(issued.pair_url.as_deref(), Some("https://x/pair#token=AB12"));

        let linked: Vec<Linked> =
            parse("[{\"urls\":[\"https://a.internal\"],\"status\":\"reachable\",\"lastError\":null}]").unwrap();
        assert_eq!(linked[0].status, "reachable");
    }

    #[test]
    fn an_old_install_is_moved_onto_wireguard() {
        assert_eq!(
            super::bound_to("BIND_IP=0.0.0.0\nPORT=3773\n", "10.213.7.1"),
            "BIND_IP=10.213.7.1\nPORT=3773\n"
        );
    }

    #[test]
    fn versions_are_plain() {
        assert!(is_version("0.1.17-nightly.20261213.6158"));
        assert!(!is_version("0.1.16 && rm"));
        assert!(!is_version(""));
    }
}
