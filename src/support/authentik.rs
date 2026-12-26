//! Single sign-on through a one-click Authentik. Catalog apps that speak OpenID Connect
//! (Grafana, Forgejo) sign in through it, and any HTTP domain can sit behind its embedded
//! outpost, which Traefik asks before every request.
//!
//! The hub never calls Authentik's API: it applies blueprints inside the Authentik container
//! with `ak shell`, the way T3 Code is driven, so it needs no token and no route to the port.
//! Scripts, and the secrets in them, go in on stdin.
//! Everything converges after deploys: linking only records the choice and redeploys, and the
//! deploy hook pushes the provider to Authentik (and the login source to Forgejo).
//!
//! Everything that connects something new, or pushes into Authentik or an app because of it,
//! takes a `ReadyAuthentik`: an install whose admin the hub made and proved during setup.
//! Disconnecting takes any install, and what was connected before stays connected.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use hub_ops::{Action, Containers};
use laravel::model::update;
use laravel::str::random;
use laravel::task;
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::config::hub::Hub;
use crate::models::{Outpost, Service, ServiceDomain, SsoProvider, parse_env};
use crate::support::authentik_setup::{self, ReadyAuthentik};
use crate::support::authentik_shell::{ADMINS, retry, script, shell};
use crate::support::sso_wiring::{self, Subject};
use crate::support::{catalog, databases, deploys, outposts, proxies};

/// The name of Forgejo's login source; it is part of the callback URL.
const FORGEJO_SOURCE: &str = "authentik";

/// A catalog app that signs in through Authentik.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Client {
    Grafana,
    Forgejo,
}

impl Client {
    pub fn of(service: &Service) -> Option<Self> {
        if runs(service, "grafana") {
            Some(Self::Grafana)
        } else if runs(service, "forgejo") {
            Some(Self::Forgejo)
        } else {
            None
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Grafana => "Grafana",
            Self::Forgejo => "Forgejo",
        }
    }

    /// Where Authentik sends the browser back to, under the app's own URL.
    fn callback(self, root_url: &str) -> String {
        match self {
            Self::Grafana => format!("{root_url}login/generic_oauth"),
            Self::Forgejo => format!("{root_url}user/oauth2/{FORGEJO_SOURCE}/callback"),
        }
    }
}

pub fn is_authentik(service: &Service) -> bool {
    runs(service, "authentik")
}

fn runs(service: &Service, app: &str) -> bool {
    catalog::find(app).is_some_and(|app| catalog::runs(service, app))
}

/// Every Authentik install, oldest first.
pub async fn installs() -> laravel::Result<Vec<Service>> {
    Ok(Service::query()
        .order_by(Service::id.asc())
        .get()
        .await?
        .into_iter()
        .filter(is_authentik)
        .collect())
}

/// The Authentik a new app in `project_id` signs in through without being asked: the
/// project's own, else the only one there is. `Err` when there is one that isn't ready.
pub async fn default_for(project_id: u64) -> laravel::Result<Option<Result<ReadyAuthentik, String>>> {
    let all = installs().await?;
    let chosen = match all.iter().find(|s| s.project_id == project_id) {
        Some(own) => own,
        None if all.len() == 1 => &all[0],
        None => return Ok(None),
    };

    authentik_setup::ready(chosen).await.map(Some)
}

/// The URL an app calls itself by, always ending in `/`.
pub fn root_url(service: &Service) -> Option<String> {
    let url = service.variables().remove("ROOT_URL")?;
    let url = url.trim();
    if url.is_empty() {
        return None;
    }

    Some(if url.ends_with('/') {
        url.to_owned()
    } else {
        format!("{url}/")
    })
}

/// The longest slug the hub gives Authentik.
const SLUG_LENGTH: usize = 50;

/// Authentik's names for one app or domain: the application slug and the provider name. A name
/// that doesn't fit as it is gets a piece of its hash, so `a-b.com` and `a.b.com` stay apart.
fn slug_for(name: &str) -> String {
    let fits = name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    let slug = plain_slug(name);
    if fits && slug == format!("rizzy-{name}") {
        return slug;
    }
    let hash = hex::encode(&Sha256::digest(name)[..4]);
    let kept: String = slug.chars().take(SLUG_LENGTH - hash.len() - 1).collect();

    format!("{}-{hash}", kept.trim_end_matches('-'))
}

/// The slug alone, as guards got it before hashes: different names can share one.
fn plain_slug(name: &str) -> String {
    let slug: String = format!("rizzy-{name}")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .take(SLUG_LENGTH)
        .collect();

    slug.trim_end_matches('-').to_owned()
}

/// The group whose members may sign in to one application in Authentik. The hub makes it with only
/// the admin in it; who else belongs there is decided in Authentik.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessGroup {
    pub name: String,
    /// Authentik's id of it.
    pub uuid: String,
}

/// What a new guard for `hostname` is called in Authentik.
pub fn guard_slug(hostname: &str) -> String {
    slug_for(hostname)
}

/// What the domain's guard is called in Authentik; one from before slugs were stored keeps its
/// old name.
pub fn slug_of_guard(domain: &ServiceDomain) -> String {
    domain
        .guard_slug
        .clone()
        .unwrap_or_else(|| plain_slug(&domain.hostname))
}

/// Points `client` at `authentik`, once that confirmed it is the one the hub set up: fresh
/// client credentials in its environment, refreshed Grafana Compose file when an older install
/// lacks the sign-in variables. Deploy it next.
pub async fn link(hub: &Hub, client: &mut Service, authentik: &ReadyAuthentik) -> Result<Client, String> {
    let Some(kind) = Client::of(client) else {
        return Err("Only Grafana and Forgejo from the catalog sign in through Authentik.".into());
    };
    if root_url(client).is_none() {
        return Err(format!("{} has no ROOT_URL in its environment.", client.name));
    }
    let Some(authentik_url) = root_url(authentik) else {
        return Err(format!("{} has no ROOT_URL in its environment.", authentik.name));
    };
    authentik_setup::confirm_now(hub, authentik).await?;

    // A link made before keeps its name in Authentik...
    let slug = match client.variables().remove("SSO_SLUG") {
        Some(slug) if client.authentik_id == Some(authentik.id) => slug,
        _ => slug_for(&client.app_name),
    };
    let variables = [
        ("SSO_ENABLED", "true".to_owned()),
        ("SSO_CLIENT_ID", random(40)),
        ("SSO_CLIENT_SECRET", random(64)),
        ("SSO_URL", authentik_url.clone()),
        ("SSO_SLUG", slug.clone()),
        (
            "SSO_SIGNOUT_URL",
            format!("{authentik_url}application/o/{slug}/end-session/"),
        ),
    ];
    let env = with_sign_in(
        client.env.as_deref().map(String::as_str).unwrap_or_default(),
        &variables,
    );
    let compose = match kind {
        Client::Grafana if !client.compose.contains("SSO_CLIENT_ID") => {
            match catalog::find("grafana").filter(|app| app.released(&client.compose)) {
                Some(app) => app.compose.to_owned(),
                None => {
                    return Err(format!(
                        "The Compose file of {} was edited, so the hub leaves it alone, and it has no sign-in \
                         settings. Give its Grafana the GF_AUTH_GENERIC_OAUTH_* variables, with its client ID \
                         from ${{SSO_CLIENT_ID}}, then connect it again.",
                        client.name
                    ));
                }
            }
        }
        _ => client.compose.clone(),
    };

    update!(client {
        compose: compose,
        env: Some(env),
        authentik_id: Some(authentik.id),
    })
    .await
    .map_err(|e| e.to_string())?;
    sso_wiring::waits_for_deploy(client, authentik)
        .await
        .map_err(|e| e.to_string())?;

    Ok(kind)
}

/// Points a linked app's sign-in at where its Authentik is now, before the app's deploy:
/// Authentik's address changes when it gets a public domain. Unless the Authentik there is
/// proven, the app keeps signing in where it did.
pub async fn keep_current(hub: &Hub, client: &mut Service) -> laravel::Result<Option<String>> {
    let Some(authentik) = (match client.authentik_id {
        Some(id) => Service::find(id).await?,
        None => None,
    }) else {
        return Ok(None);
    };
    let vars = client.variables();
    let (Some(url), Some(slug)) = (root_url(&authentik), vars.get("SSO_SLUG")) else {
        return Ok(None);
    };
    if vars.get("SSO_URL") == Some(&url) {
        return Ok(None);
    }
    let confirmed = match authentik_setup::ready(&authentik).await? {
        Ok(ready) => authentik_setup::confirm_now(hub, &ready).await,
        Err(reason) => Err(reason),
    };
    if let Err(reason) = confirmed {
        return Ok(Some(format!("! Its sign-in was left as it was. {reason}")));
    }

    let variables = std::collections::BTreeMap::from([
        ("SSO_SIGNOUT_URL", format!("{url}application/o/{slug}/end-session/")),
        ("SSO_URL", url.clone()),
    ]);
    let env = crate::support::catalog::with_variables(
        client.env.as_deref().map(String::as_str).unwrap_or_default(),
        &variables,
    );
    update!(client { env: Some(env) }).await?;

    Ok(Some(format!("▸ Signs in through {url} now")))
}

/// Linked apps still pointing at an older Authentik address, which need a deploy to follow it.
async fn behind(authentik: &Service) -> laravel::Result<Vec<Service>> {
    let Some(url) = root_url(authentik) else {
        return Ok(Vec::new());
    };

    Ok(Service::query()
        .filter(Service::authentik_id.eq(authentik.id))
        .get()
        .await?
        .into_iter()
        .filter(|client| client.variables().get("SSO_URL") != Some(&url))
        .collect())
}

/// Whether the app still has the hub's sign-in variables though its Authentik is gone. It keeps
/// offering a sign-in that can't work until it is disconnected.
pub fn is_stranded(client: &Service) -> bool {
    client.authentik_id.is_none() && client.variables().contains_key("SSO_SLUG")
}

/// Takes the sign-in variables out again; Grafana falls back to its own login on the next
/// deploy.
pub async fn unlink(client: &mut Service) -> laravel::Result<()> {
    let env = with_sign_in(client.env.as_deref().map(String::as_str).unwrap_or_default(), &[]);
    update!(client {
        env: Some(env),
        authentik_id: None,
    })
    .await?;

    sso_wiring::turned_off(&Subject::App(Box::new(client.clone()))).await
}

/// `env` without any `SSO_` line, then `variables` appended.
fn with_sign_in(env: &str, variables: &[(&str, String)]) -> String {
    let mut lines: Vec<String> = env
        .lines()
        .filter(|line| !line.trim_start().starts_with("SSO_"))
        .map(str::to_owned)
        .collect();
    while lines.last().is_some_and(|line| line.trim().is_empty()) {
        lines.pop();
    }
    lines.extend(variables.iter().map(|(key, value)| format!("{key}={value}")));

    lines.join("\n") + "\n"
}

/// What signs in through this install: linked apps by name, guarded domains by hostname, its
/// outposts, and the hub itself when one of its sign-in providers is this Authentik. Removing it, or only forgetting it, would break every one of them.
pub async fn dependents(authentik: &Service) -> laravel::Result<Vec<String>> {
    // What an outpost guards goes back to its Authentik before it is removed...
    if Outpost::find_for(authentik).await?.is_some() {
        return Ok(Vec::new());
    }
    let clients = Service::query()
        .filter(Service::authentik_id.eq(authentik.id))
        .order_by(Service::name.asc())
        .get()
        .await?;
    // One that was given to another Authentik asks this one until that is ready...
    let guarded = ServiceDomain::query()
        .filter(ServiceDomain::authentik_id.eq(authentik.id) | ServiceDomain::guarded_by_id.eq(authentik.id))
        .order_by(ServiceDomain::hostname.asc())
        .get()
        .await?;

    let mut outposts = Vec::new();
    for outpost in Outpost::of(authentik).await? {
        outposts.push(Service::find_or_fail(outpost.service_id).await?.name);
    }

    Ok(clients
        .into_iter()
        .map(|client| client.name)
        .chain(
            guarded
                .into_iter()
                .filter(|domain| domain.service_id != Some(authentik.id))
                .map(|domain| domain.hostname),
        )
        .chain(outposts)
        .chain(panel_providers(authentik).await?)
        .collect())
}

/// The hub's own sign-in providers whose issuer is an address of this install.
async fn panel_providers(authentik: &Service) -> laravel::Result<Vec<String>> {
    let host = |url: &str| {
        let url = url::Url::parse(url).ok()?;
        Some((url.host_str()?.to_owned(), url.port_or_known_default()?))
    };
    let mut addresses: Vec<_> = root_url(authentik).and_then(|url| host(&url)).into_iter().collect();
    let domains = ServiceDomain::query()
        .filter(ServiceDomain::service_id.eq(authentik.id))
        .filter(ServiceDomain::protocol.eq("http"))
        .get()
        .await?;
    addresses.extend(domains.into_iter().map(|domain| (domain.hostname, 443)));

    Ok(SsoProvider::query()
        .filter(SsoProvider::enabled.eq(true))
        .order_by(SsoProvider::name.asc())
        .get()
        .await?
        .into_iter()
        .filter(|provider| host(&provider.issuer).is_some_and(|issuer| addresses.contains(&issuer)))
        .map(|provider| format!("this hub's own sign-in ({})", provider.name))
        .collect())
}

/// Drops what an earlier hub kept in Authentik's environment to make its admin with. The
/// password in there was typed by a person, and nothing reads it any more.
pub async fn forget_first_admin(service: &mut Service) -> laravel::Result<()> {
    let env = service.env.as_deref().map(String::as_str).unwrap_or_default();
    let is_leftover = |line: &str| line.trim_start().starts_with("FIRST_ADMIN_");
    if !env.lines().any(is_leftover) || !is_authentik(service) {
        return Ok(());
    }
    let kept: String = env.split_inclusive('\n').filter(|line| !is_leftover(line)).collect();

    update!(service { env: Some(kept) }).await
}

/// What an app proves itself to Authentik with.
const CLIENT_SECRET: &str = "SSO_CLIENT_SECRET";

/// The variables nobody has to read.
const SECRETS: [&str; 2] = [CLIENT_SECRET, outposts::TOKEN];

/// Shown in the secret's place. Saved back unchanged, it means the stored secret.
const HIDDEN: &str = "(hidden)";

/// `env` for the service page, with the sign-in secrets hidden.
pub fn hide_secrets(env: &str) -> String {
    replace_secrets(env, |_, value| (!value.is_empty()).then(|| HIDDEN.to_owned()))
}

/// The edited `env` with a secret that is still hidden put back from the `saved` one.
pub fn restore_secrets(env: &str, saved: &str) -> String {
    let saved = parse_env(saved);
    replace_secrets(env, |name, value| saved.get(name).cloned().filter(|_| value == HIDDEN))
}

fn replace_secrets(env: &str, replacement: impl Fn(&str, &str) -> Option<String>) -> String {
    env.split_inclusive('\n')
        .map(|line| match line.split_once('=') {
            Some((key, value)) if SECRETS.contains(&key.trim()) => match replacement(key.trim(), value.trim()) {
                Some(value) => format!("{}={value}{}", key.trim(), if line.ends_with('\n') { "\n" } else { "" }),
                None => line.to_owned(),
            },
            _ => line.to_owned(),
        })
        .collect()
}

/// Runs after a successful deploy. An app pushes its own provider; Authentik itself goes on
/// with its setup and then pushes everything that signs in through it, so the order things
/// were installed in never matters. An Authentik that isn't ready gets nothing pushed.
pub async fn deployed(hub: &Hub, service: &Service) -> laravel::Result<Option<String>> {
    if is_authentik(service) {
        return authentik_deployed(hub, service).await;
    }
    let Some(authentik) = (match service.authentik_id {
        Some(id) => Service::find(id).await?,
        None => None,
    }) else {
        return Ok(None);
    };
    let result = match authentik_setup::ready(&authentik).await? {
        Ok(ready) => sync_client(hub, service, &ready).await,
        Err(reason) => Err(format!("kept as it was. {reason}")),
    };

    Ok(Some(outcome("Authentik sign-in", result)))
}

async fn authentik_deployed(hub: &Hub, service: &Service) -> laravel::Result<Option<String>> {
    let mut report: Vec<String> = authentik_setup::deployed(hub, service).await?.into_iter().collect();

    let behind = behind(service).await?;
    let clients: Vec<Service> = Service::query()
        .filter(Service::authentik_id.eq(service.id))
        .get()
        .await?
        .into_iter()
        .filter(|client| !behind.iter().any(|b| b.id == client.id))
        .collect();
    let guarded = ServiceDomain::query()
        .filter(ServiceDomain::authentik_id.eq(service.id))
        .get()
        .await?;

    let ready = authentik_setup::ready(service).await?;
    match &ready {
        Ok(ready) => {
            for client in &clients {
                report.push(outcome(client.name.as_str(), sync_client(hub, client, ready).await));
            }
            for domain in &guarded {
                report.push(outcome(domain.hostname.as_str(), sync_guard(hub, domain, ready).await));
            }
        }
        Err(reason) if clients.is_empty() && behind.is_empty() && guarded.is_empty() => {
            report.push(format!("! {reason}"))
        }
        Err(reason) => report.push(format!("! What is connected already was kept as it was. {reason}")),
    }
    // Its port may have changed, or it was something else for a while...
    if let Err(error) = proxies::sync_guarded_by(hub, service).await? {
        report.push(format!(
            "! The proxy of a domain behind a sign-in did not apply the change: {error}"
        ));
    }
    // The links follow a proven Authentik to its new address; their own deploy does the rest.
    for client in behind.into_iter().filter(|_| ready.is_ok()) {
        deploys::start_by(deploys::Trigger::Hub, &client, deploys::Action::Deploy, hub.clone()).await?;
        report.push(format!(
            "▸ Redeploying {} to sign in at Authentik's new address",
            client.name
        ));
    }
    if let Ok(ready) = &ready {
        report.extend(sso_wiring::ready(hub, ready).await?);
    }

    Ok((!report.is_empty()).then(|| report.join("\n")))
}

fn outcome(what: &str, result: Result<String, String>) -> String {
    match result {
        Ok(done) => format!("✓ {what}: {done}"),
        Err(error) => format!("! {what}: {error}"),
    }
}

/// Makes Authentik know the app as an OpenID Connect client, and Forgejo know Authentik as a
/// login source.
pub async fn sync_client(hub: &Hub, client: &Service, authentik: &ReadyAuthentik) -> Result<String, String> {
    let outcome = connect_client(hub, client, authentik).await;
    sso_wiring::record(&Subject::App(Box::new(client.clone())), authentik, &outcome).await;

    outcome.map(|group| match group {
        Some(group) => format!(
            "signs in through {}, for members of the group {}.",
            authentik.name, group.name
        ),
        None => format!(
            "signs in through {}, for everyone with an account there. Connect it again on Single sign-on to limit that.",
            authentik.name
        ),
    })
}

async fn connect_client(
    hub: &Hub,
    client: &Service,
    authentik: &ReadyAuthentik,
) -> Result<Option<AccessGroup>, String> {
    let slug = client.variables().remove("SSO_SLUG").unwrap_or_default();
    let provider = turn(&provider_turn(authentik, &slug)).await;
    let linked = still_linked(client, authentik).await?;
    let (kind, group) = push_provider(hub, &linked, authentik).await?;
    drop(provider);

    if kind == Client::Forgejo {
        let _source = turn(&source_turn(client)).await;
        let linked = still_linked(client, authentik).await?;
        let vars = linked.variables();
        let variable = |name: &str| vars.get(name).map(String::as_str).ok_or(NOT_LINKED);
        let discovery = format!(
            "{}application/o/{}/.well-known/openid-configuration",
            variable("SSO_URL")?,
            variable("SSO_SLUG")?
        );
        let credentials = (variable("SSO_CLIENT_ID")?, variable(CLIENT_SECRET)?, discovery.as_str());
        forgejo_source(hub, &linked, Some(credentials)).await?;
    }

    Ok(group)
}

const NOT_LINKED: &str = "its SSO_ variables are missing. Link it to Authentik again.";

/// The app as it is now, which may have been disconnected or linked again since the caller read it.
async fn still_linked(client: &Service, authentik: &Service) -> Result<Service, String> {
    Service::find(client.id)
        .await
        .map_err(|e| e.to_string())?
        .filter(|client| client.authentik_id == Some(authentik.id))
        .ok_or_else(|| format!("it no longer signs in through {}.", authentik.name))
}

/// Adding something to Authentik or Forgejo and removing it again both retry for minutes while
/// the app starts, so they take turns, and each looks at the database once it has its turn. The
/// last link or unlink wins, however long an earlier one took.
async fn turn(name: &str) -> tokio::sync::OwnedMutexGuard<()> {
    static TURNS: LazyLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> = LazyLock::new(Mutex::default);

    let queue = Arc::clone(
        TURNS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(name.to_owned())
            .or_default(),
    );
    queue.lock_owned().await
}

fn provider_turn(authentik: &Service, slug: &str) -> String {
    format!("provider {} {slug}", authentik.id)
}

fn source_turn(client: &Service) -> String {
    format!("source {}", client.id)
}

async fn push_provider(
    hub: &Hub,
    client: &Service,
    authentik: &ReadyAuthentik,
) -> Result<(Client, Option<AccessGroup>), String> {
    let kind = Client::of(client).ok_or("not an app that signs in through Authentik")?;
    let vars = client.variables();
    let (Some(id), Some(secret), Some(slug)) =
        (vars.get("SSO_CLIENT_ID"), vars.get(CLIENT_SECRET), vars.get("SSO_SLUG"))
    else {
        return Err(NOT_LINKED.into());
    };
    let root = root_url(client).ok_or("it has no ROOT_URL")?;

    let blueprint = oidc_blueprint(&OidcApp {
        slug,
        name: &client.name,
        client_id: id,
        client_secret: secret,
        callback: &kind.callback(&root),
        launch_url: &root,
        sub_mode: None,
    });
    let limit = is_limited(&Subject::App(Box::new(client.clone()))).await?;
    let group = import(hub, authentik, &blueprint, slug, limit, None).await?;

    Ok((kind, group))
}

/// What the hub itself is called in Authentik.
pub const PANEL_SLUG: &str = "rizzy-hub-panel";

/// The hub as a client of Authentik. `sub_mode` makes an account's subject its own id there, which
/// is what the hub knows of the admin it made.
pub async fn push_panel(
    hub: &Hub,
    authentik: &ReadyAuthentik,
    client_id: &str,
    client_secret: &str,
    callback: &str,
) -> Result<AccessGroup, String> {
    let _provider = turn(&provider_turn(authentik, PANEL_SLUG)).await;
    let blueprint = oidc_blueprint(&OidcApp {
        slug: PANEL_SLUG,
        name: "Rizzy Hub",
        client_id,
        client_secret,
        callback,
        launch_url: laravel::config().app.url.as_str(),
        sub_mode: Some("user_uuid"),
    });

    import(hub, authentik, &blueprint, PANEL_SLUG, true, None)
        .await?
        .ok_or_else(|| "Authentik didn't say which group may sign in to the hub.".into())
}

/// Takes the hub out of Authentik, unless it signs in there after all: password logins may be off.
pub async fn forget_panel(hub: &Hub, authentik: &Service) -> Result<(), String> {
    let _provider = turn(&provider_turn(authentik, PANEL_SLUG)).await;
    if sso_wiring::panel_is_connected().await.map_err(|e| e.to_string())? {
        return Ok(());
    }

    let removal = removal_script(PANEL_SLUG, Kind::Oidc);
    shell().await?.apply(hub, authentik, &removal).await.map(drop)
}

/// Takes the app out of Authentik and, for Forgejo, its login source out of Forgejo, unless it
/// was linked again meanwhile. `authentik` is `None` when that install is gone.
pub async fn forget_client(hub: &Hub, client: &Service, authentik: Option<&Service>, slug: &str) -> Result<(), String> {
    let provider = match authentik {
        Some(authentik) => forget_provider(hub, authentik, slug).await,
        None => Ok(()),
    };
    let source = match Client::of(client) {
        Some(Client::Forgejo) => forget_source(hub, client).await,
        _ => Ok(()),
    };

    provider.and(source)
}

async fn forget_provider(hub: &Hub, authentik: &Service, slug: &str) -> Result<(), String> {
    let _provider = turn(&provider_turn(authentik, slug)).await;
    let used = Service::query()
        .filter(Service::authentik_id.eq(authentik.id))
        .get()
        .await
        .map_err(|e| e.to_string())?
        .iter()
        .any(|client| client.variables().get("SSO_SLUG").is_some_and(|theirs| theirs == slug));
    if used {
        return Ok(());
    }

    let removal = removal_script(slug, Kind::Oidc);
    shell().await?.apply(hub, authentik, &removal).await.map(drop)
}

async fn forget_source(hub: &Hub, forgejo: &Service) -> Result<(), String> {
    let _source = turn(&source_turn(forgejo)).await;
    match Service::find(forgejo.id).await.map_err(|e| e.to_string())? {
        Some(now) if now.authentik_id.is_none() => forgejo_source(hub, &now, None).await,
        _ => Ok(()),
    }
}

/// Makes Authentik's embedded outpost answer for the domain: a forward-auth proxy provider for
/// it, added to the outpost, whose own address is set to Authentik's URL so sign-in redirects
/// land there.
pub async fn sync_guard(hub: &Hub, domain: &ServiceDomain, authentik: &ReadyAuthentik) -> Result<String, String> {
    let outcome = connect_guard(hub, domain, authentik).await;
    sso_wiring::record(&Subject::Guard(Box::new(domain.clone())), authentik, &outcome).await;

    outcome.map(|group| match group {
        Some(group) => format!(
            "{} asks everyone to sign in first, and lets members of the group {} in.",
            authentik.name, group.name
        ),
        None => format!(
            "{} asks everyone to sign in first, and lets everyone with an account there in. Connect it again on Single \
             sign-on to limit that.",
            authentik.name
        ),
    })
}

/// `sync_guard` without writing down how it went.
pub async fn connect_guard(
    hub: &Hub,
    domain: &ServiceDomain,
    authentik: &ReadyAuthentik,
) -> Result<Option<AccessGroup>, String> {
    let url = root_url(authentik).ok_or("Authentik has no ROOT_URL")?;
    let slug = own_slug(domain).await.map_err(|e| e.to_string())?;
    let _provider = turn(&provider_turn(authentik, &slug)).await;
    let now = ServiceDomain::find(domain.id).await.map_err(|e| e.to_string())?;
    if now.is_none_or(|now| now.authentik_id != Some(authentik.id)) {
        return Err(format!("{} no longer guards it.", authentik.name));
    }
    let blueprint = guard_blueprint(&slug, &domain.hostname);

    let limit = is_limited(&Subject::Guard(Box::new(domain.clone()))).await?;

    import(hub, authentik, &blueprint, &slug, limit, Some(&url)).await
}

/// The slug of the domain's guard, renamed first if another domain's guard has the same one.
async fn own_slug(domain: &ServiceDomain) -> laravel::Result<String> {
    let slug = slug_of_guard(domain);
    let shared = guards_called(domain.authentik_id, &slug)
        .await?
        .iter()
        .any(|other| other.hostname != domain.hostname);
    if !shared {
        return Ok(slug);
    }

    let slug = guard_slug(&domain.hostname);
    let mut domain = domain.clone();
    update!(domain {
        guard_slug: Some(slug.clone())
    })
    .await?;

    Ok(slug)
}

/// The domains whose guard in this Authentik is called `slug`.
async fn guards_called(authentik_id: Option<u64>, slug: &str) -> laravel::Result<Vec<ServiceDomain>> {
    let Some(authentik_id) = authentik_id else {
        return Ok(Vec::new());
    };

    Ok(ServiceDomain::query()
        .filter(ServiceDomain::authentik_id.eq(authentik_id))
        .get()
        .await?
        .into_iter()
        .filter(|domain| slug_of_guard(domain) == slug)
        .collect())
}

/// Takes the guard called `slug` out of Authentik, unless a domain still uses it.
pub async fn forget_guard(hub: &Hub, slug: &str, authentik: &Service) -> Result<(), String> {
    let _provider = turn(&provider_turn(authentik, slug)).await;
    let used = guards_called(Some(authentik.id), slug)
        .await
        .map_err(|e| e.to_string())?;
    if !used.is_empty() {
        return Ok(());
    }
    let removal = removal_script(slug, Kind::Proxy);
    shell().await?.apply(hub, authentik, &removal).await.map(drop)
}

/// Takes the guards of domains that were just removed out of their Authentik, in the background.
pub fn forget_guards_later(hub: &Hub, removed: Vec<ServiceDomain>) -> laravel::Result<()> {
    let guards: Vec<_> = removed
        .into_iter()
        .filter_map(|domain| Some((domain.authentik_id?, domain)))
        .collect();
    if guards.is_empty() {
        return Ok(());
    }

    let hub = hub.clone();
    task::background(async move {
        for (authentik, domain) in guards {
            if let Some(authentik) = Service::find(authentik).await?
                && let Err(error) = forget_guard(&hub, &slug_of_guard(&domain), &authentik).await
            {
                tracing::warn!(%error, domain = %domain.hostname, "couldn't remove the domain from Authentik");
            }
        }
        Ok(())
    })?;

    Ok(())
}

/// Takes an app whose service was just removed out of its Authentik, in the background.
pub fn forget_removed_later(hub: &Hub, removed: &Service) -> laravel::Result<()> {
    let (Some(authentik), Some(slug)) = (removed.authentik_id, removed.variables().remove("SSO_SLUG")) else {
        return Ok(());
    };

    let (hub, name) = (hub.clone(), removed.name.clone());
    task::background(async move {
        if let Some(authentik) = Service::find(authentik).await?
            && let Err(error) = forget_provider(&hub, &authentik, &slug).await
        {
            tracing::warn!(%error, service = %name, "couldn't remove the app from Authentik");
        }
        Ok(())
    })?;

    Ok(())
}

/// Pushes something new into Authentik, once Authentik itself confirmed it is still the one the
/// hub set up. The script asks that again as it writes: this can retry for minutes, long enough
/// for another Authentik to take its place. `slug` names the application in the blueprint, which
/// only its own group may use, and `outpost` is Authentik's URL when it is a guard. Without `limit`
/// an application Authentik already has without a group stays open to everybody, and `None` says so.
async fn import(
    hub: &Hub,
    authentik: &ReadyAuthentik,
    blueprint: &str,
    slug: &str,
    limit: bool,
    outpost: Option<&str>,
) -> Result<Option<AccessGroup>, String> {
    authentik_setup::confirm(hub, authentik).await?;
    let script = script(
        APPLY,
        &json!({
            "blueprint": blueprint,
            "admin": authentik.admin_uuid(),
            "access": slug,
            "limit": limit,
            "forget": null,
            "outpost": outpost.map(|url| json!({ "provider": slug, "url": url })),
        }),
    );
    let uuid = shell().await?.apply(hub, authentik, &script).await?;

    Ok(uuid.map(|uuid| AccessGroup {
        name: slug.to_owned(),
        uuid,
    }))
}

async fn is_limited(subject: &Subject) -> Result<bool, String> {
    sso_wiring::is_limited(subject).await.map_err(|e| e.to_string())
}

/// Adds, updates (`Some`) or deletes (`None`) Forgejo's Authentik login source. Authentik's
/// admins become Forgejo admins.
async fn forgejo_source(hub: &Hub, forgejo: &Service, credentials: Option<(&str, &str, &str)>) -> Result<(), String> {
    let containers = deploys::containers(forgejo, hub).await.map_err(|e| e.to_string())?;
    let links = databases::links(forgejo).await.map_err(|e| e.to_string())?;
    let stack = links.stack(forgejo).map_err(|e| e.to_string())?;
    let container = stack.container_name("forgejo");
    let cli = |args: Vec<String>| {
        let containers: &Containers = &containers;
        let container = container.clone();
        async move {
            let refs: Vec<&str> = args.iter().map(String::as_str).collect();
            containers
                .exec_in_as(&container, Some("git"), &refs)
                .await
                .map_err(|e| e.to_string())
        }
    };

    let listed = retry(|| cli(words(&["forgejo", "admin", "auth", "list"]))).await?;
    let existing = source_id(&listed);
    let Some((key, secret, discovery)) = credentials else {
        return match existing {
            Some(id) => cli(words(&["forgejo", "admin", "auth", "delete", "--id", &id]))
                .await
                .map(drop),
            None => Ok(()),
        };
    };

    // Forgejo's command takes the client secret only as an argument, which every process list on
    // the machine shows, so it goes into Forgejo's database on stdin instead.
    let database = stack
        .services
        .iter()
        .find(|service| service.image.contains("postgres"))
        .map(|service| stack.container_name(&service.name))
        .ok_or("Forgejo's Compose file has no PostgreSQL, which the hub needs to store the client secret.")?;
    let sql = |script: String| {
        let (containers, database) = (&containers, &database);
        async move {
            containers
                .exec_with_input(database, None, &["sh", "-c", PSQL], &script)
                .await
                .map_err(|e| e.to_string())
        }
    };
    let before = sql(SOURCE_FINGERPRINT.to_owned()).await?;

    let mut args = match &existing {
        Some(id) => words(&["forgejo", "admin", "auth", "update-oauth", "--id", id]),
        None => words(&["forgejo", "admin", "auth", "add-oauth"]),
    };
    args.extend(words(&[
        "--name",
        FORGEJO_SOURCE,
        "--provider",
        "openidConnect",
        "--key",
        key,
        "--auto-discover-url",
        discovery,
        "--scopes",
        "email",
        "--scopes",
        "profile",
        "--group-claim-name",
        "groups",
        "--admin-group",
        ADMINS,
    ]));
    cli(args).await?;
    let after = sql(format!("{}{SOURCE_FINGERPRINT}", secret_update(secret))).await?;

    // A running Forgejo keeps signing in with the source it read first.
    if existing.is_some() && before != after {
        containers
            .act(&container, Action::Restart)
            .await
            .map_err(|e| format!("Forgejo has to be restarted to use its new sign-in: {e}"))?;
    }

    Ok(())
}

/// Runs SQL from stdin as the owner of the container's own database.
const PSQL: &str = r#"exec psql -qAt -v ON_ERROR_STOP=1 -U "$POSTGRES_USER" -d "$POSTGRES_DB""#;

/// Changes when anything does that Forgejo signs in with.
const SOURCE_FINGERPRINT: &str = "SELECT md5(concat_ws(' ', cfg::jsonb->>'ClientID', cfg::jsonb->>'ClientSecret', \
     cfg::jsonb->>'OpenIDConnectAutoDiscoveryURL')) FROM login_source WHERE name = 'authentik';\n";

fn secret_update(secret: &str) -> String {
    format!(
        "UPDATE login_source SET cfg = jsonb_set(cfg::jsonb, '{{ClientSecret}}', to_jsonb('{}'::text))::text \
         WHERE name = '{FORGEJO_SOURCE}';\n",
        secret.replace('\'', "''")
    )
}

fn words(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|part| (*part).to_owned()).collect()
}

/// The id of the `authentik` source in `forgejo admin auth list` output.
fn source_id(listed: &str) -> Option<String> {
    listed.lines().skip(1).find_map(|line| {
        let mut columns = line.split_whitespace();
        let id = columns.next()?;
        (columns.next()? == FORGEJO_SOURCE).then(|| id.to_owned())
    })
}

/// YAML and Python both read a JSON string as the same string, quotes and all.
fn quoted(value: &str) -> String {
    serde_json::to_string(value).expect("strings always serialize")
}

struct OidcApp<'a> {
    slug: &'a str,
    name: &'a str,
    client_id: &'a str,
    client_secret: &'a str,
    callback: &'a str,
    launch_url: &'a str,
    /// What an account's subject is; `None` leaves Authentik's own choice, which the accounts that
    /// apps already have are linked by.
    sub_mode: Option<&'a str>,
}

const FLOWS: &str =
    "      authorization_flow: !Find [authentik_flows.flow, [slug, default-provider-authorization-implicit-consent]]
      invalidation_flow: !Find [authentik_flows.flow, [slug, default-provider-invalidation-flow]]
";

fn oidc_blueprint(app: &OidcApp) -> String {
    let scope = |name: &str| {
        format!(
            "        - !Find [authentik_providers_oauth2.scopemapping, [managed, goauthentik.io/providers/oauth2/scope-{name}]]\n"
        )
    };
    format!(
        "version: 1
metadata:
  name: {name}
entries:
  - model: authentik_providers_oauth2.oauth2provider
    id: provider
    identifiers:
      name: {slug}
    attrs:
{FLOWS}      client_type: confidential
      # Authentik 2026.x refuses every grant type a provider doesn't list.
      grant_types:
        - authorization_code
        - refresh_token
      client_id: {client_id}
      client_secret: {client_secret}
      redirect_uris:
        - matching_mode: strict
          url: {callback}
          redirect_uri_type: authorization
      signing_key: !Find [authentik_crypto.certificatekeypair, [name, authentik Self-signed Certificate]]
{sub_mode}      property_mappings:
{openid}{email}{profile}  - model: authentik_core.application
    identifiers:
      slug: {slug}
    attrs:
      name: {app_name}
      provider: !KeyOf provider
      meta_launch_url: {launch_url}
",
        name = quoted(&format!("Rizzy Hub {}", app.slug)),
        slug = quoted(app.slug),
        client_id = quoted(app.client_id),
        client_secret = quoted(app.client_secret),
        callback = quoted(app.callback),
        app_name = quoted(app.name),
        launch_url = quoted(app.launch_url),
        sub_mode = app
            .sub_mode
            .map(|mode| format!("      sub_mode: {mode}\n"))
            .unwrap_or_default(),
        openid = scope("openid"),
        email = scope("email"),
        profile = scope("profile"),
    )
}

fn guard_blueprint(slug: &str, hostname: &str) -> String {
    format!(
        "version: 1
metadata:
  name: {name}
entries:
  - model: authentik_providers_proxy.proxyprovider
    id: provider
    identifiers:
      name: {slug}
    attrs:
{FLOWS}      mode: forward_single
      external_host: {external}
  - model: authentik_core.application
    identifiers:
      slug: {slug}
    attrs:
      name: {hostname}
      provider: !KeyOf provider
",
        name = quoted(&format!("Rizzy Hub {slug}")),
        slug = quoted(slug),
        external = quoted(&format!("https://{hostname}")),
        hostname = quoted(hostname),
    )
}

#[derive(Clone, Copy)]
enum Kind {
    Oidc,
    Proxy,
}

fn removal_blueprint(slug: &str, kind: Kind) -> String {
    let model = match kind {
        Kind::Oidc => "authentik_providers_oauth2.oauth2provider",
        Kind::Proxy => "authentik_providers_proxy.proxyprovider",
    };
    format!(
        "version: 1
metadata:
  name: {name}
entries:
  - model: authentik_core.application
    state: absent
    identifiers:
      slug: {slug}
  - model: {model}
    state: absent
    identifiers:
      name: {slug}
",
        name = quoted(&format!("Rizzy Hub {slug} removal")),
        slug = quoted(slug),
    )
}

/// Puts a blueprint into Authentik as long as `admin` is an admin there, lets only the group of the
/// application `access` use it, and for a guard hands the provider to the embedded outpost.
const APPLY: &str = include_str!("../../resources/authentik/apply.py");

/// Taking something out, with its group, is right in any Authentik, so this asks for no admin.
fn removal_script(slug: &str, kind: Kind) -> String {
    script(
        APPLY,
        &json!({
            "blueprint": removal_blueprint(slug, kind),
            "admin": null,
            "access": null,
            "forget": slug,
            "outpost": null,
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_cannot_break_out_of_the_blueprint() {
        let blueprint = oidc_blueprint(&OidcApp {
            slug: "rizzy-home-grafana",
            name: "Grafana\"\n  - model: authentik_core.user",
            client_id: "id",
            client_secret: "secret",
            callback: "https://grafana.example.com/login/generic_oauth",
            launch_url: "https://grafana.example.com/",
            sub_mode: None,
        });

        let entries = blueprint.lines().filter(|line| line.starts_with("  - model:")).count();
        assert_eq!(entries, 2);
        assert!(blueprint.contains("name: \"Grafana\\\"\\n  - model: authentik_core.user\""));
        assert!(blueprint.contains("url: \"https://grafana.example.com/login/generic_oauth\""));
        assert!(blueprint.contains("scope-openid]]\n        - !Find"));
        assert!(blueprint.contains("grant_types:\n        - authorization_code\n        - refresh_token\n"));
    }

    #[test]
    fn slugs_are_short_lowercase_and_dashed() {
        assert_eq!(slug_for("grafana-1skc61"), "rizzy-grafana-1skc61");
        assert_eq!(plain_slug("app.example.com"), "rizzy-app-example-com");
        for name in ["app.example.com".to_owned(), "x".repeat(80), "Блог".to_owned()] {
            let slug = slug_for(&name);
            assert!(slug.len() <= SLUG_LENGTH, "{slug}");
            assert!(
                slug.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
                "{slug}"
            );
        }
    }

    #[test]
    fn names_that_look_alike_get_different_slugs() {
        assert_ne!(slug_for("a-b.com"), slug_for("a.b.com"));
        assert_ne!(
            slug_for(&format!("{}a", "x".repeat(60))),
            slug_for(&format!("{}b", "x".repeat(60)))
        );
    }

    #[test]
    fn linking_replaces_only_the_sign_in_variables() {
        let env = with_sign_in(
            "PORT=3000\nSSO_CLIENT_ID=old\nROOT_URL=https://g/\n\n",
            &[("SSO_CLIENT_ID", "new".into())],
        );

        assert_eq!(env, "PORT=3000\nROOT_URL=https://g/\nSSO_CLIENT_ID=new\n");
        assert_eq!(parse_env(&with_sign_in(&env, &[])).len(), 2);
    }

    #[test]
    fn forgejo_source_ids_are_read_from_the_listing() {
        let listed = "ID   Name        Type    Enabled\n1    github      OAuth2  true\n4    authentik   OAuth2  true\n";

        assert_eq!(source_id(listed), Some("4".into()));
        assert_eq!(source_id("ID Name Type Enabled\n"), None);
    }

    #[test]
    fn a_secret_cannot_end_its_sql_string() {
        let sql = secret_update("a'; DROP TABLE users; --");

        assert!(sql.contains("to_jsonb('a''; DROP TABLE users; --'::text)"));
    }

    #[test]
    fn callbacks_follow_each_apps_own_path() {
        assert_eq!(
            Client::Forgejo.callback("https://git.example.com/"),
            "https://git.example.com/user/oauth2/authentik/callback"
        );
        assert_eq!(
            Client::Grafana.callback("http://10.213.7.3:3000/"),
            "http://10.213.7.3:3000/login/generic_oauth"
        );
    }
}
