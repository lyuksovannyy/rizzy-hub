//! Outposts of the hub's Authentik on other servers. Authentik itself is on one machine; a proxy
//! elsewhere asks the outpost beside it about every request instead of going through the network,
//! and goes on doing so while Authentik's machine is away.
//!
//! An outpost is an ordinary service whose Compose file and variables the hub writes. Its deploy
//! makes it known to Authentik (`keep_current`), which is also where its token comes from.
//! `support::guards` decides what each proxy asks; this module puts the guards where that wants
//! them (`assign`), watches the outposts (`check`) and takes them away again (`hand_back`).

use std::collections::BTreeMap;

use hub_ops::outpost;
use laravel::db;
use laravel::model::{create, update};
use laravel::task;
use laravel::time::Timestamp;
use serde_json::json;

use crate::config::hub::Hub;
use crate::models::{Outpost, OutpostRemoval, OutpostState, Server, Service, ServiceDomain};
use crate::support::authentik_setup::{self, ReadyAuthentik};
use crate::support::authentik_shell::{script, shell};
use crate::support::catalog::{self, App, Port, SignOn, Topology};
use crate::support::notifications::{self, Kind, Message};
use crate::support::{authentik, container_icons, deploys, guards};

/// Not in the catalog's list: it is installed as a part of Authentik.
pub const OUTPOST: App = App {
    key: "authentik-outpost",
    name: "Authentik outpost",
    summary: "",
    first_login: "",
    topology: Topology::PerServer,
    sign_on: SignOn::Provider,
    page: Some("/sso"),
    images: &["goauthentik/proxy"],
    compose: include_str!("../../resources/catalog/authentik-outpost.yml"),
    releases: &[],
    web: Port {
        variable: "PORT",
        default: 9000,
    },
    extra_ports: &[],
    secrets: &[],
    database: None,
};

/// The variable with what an outpost proves itself to Authentik with.
pub const TOKEN: &str = "OUTPOST_TOKEN";

const AT_ONCE: usize = 8;

/// Looks in a row without an answer before somebody is told, so a restart is no news.
const MISSES: i64 = 2;

/// How long a deploy waits for its outpost to answer, which it does once it has its configuration.
const STARTS_WITHIN: std::time::Duration = std::time::Duration::from_secs(60);
const START_POLL: std::time::Duration = std::time::Duration::from_secs(2);

/// Why no outpost of this Authentik can be added anywhere, if so. Doesn't ask it anything.
pub async fn blocked(core: &Service) -> laravel::Result<Option<String>> {
    if let Err(reason) = authentik_setup::ready(core).await? {
        return Ok(Some(reason));
    }

    Ok(place_in(core).await?.err())
}

/// Why this machine can't take an outpost of `core`, if so. `None` is the hub's own machine
/// before it was added as a server.
pub async fn unfit(core: &Service, server: Option<&Server>) -> laravel::Result<Option<String>> {
    if let Some(reason) = catalog::unfit(&OUTPOST, server) {
        return Ok(Some(reason));
    }
    let Some(server) = server else {
        return Ok(None);
    };
    if Outpost::query()
        .filter(Outpost::server_id.eq(server.id))
        .exists()
        .await?
    {
        return Ok(Some(format!("{} already has an outpost.", server.name)));
    }
    let at_home = Server::machine(core.server_id)
        .await?
        .is_some_and(|home| home.id == server.id);

    Ok(at_home.then(|| {
        format!(
            "{} itself runs on it, and its built-in outpost guards what the proxy there serves.",
            core.name
        )
    }))
}

/// What an outpost has to know of its Authentik.
struct Core {
    /// The outpost image of the version that Authentik runs.
    image: String,
    /// Where it is reached through the WireGuard network, which encrypts it.
    address: String,
    /// Where people sign in.
    url: String,
}

/// `Err` says why an outpost couldn't work with it.
async fn place_in(core: &Service) -> laravel::Result<Result<Core, String>> {
    let image = hub_ops::compose::images(&core.compose, &core.variables())
        .iter()
        .find_map(|image| outpost::image_beside(image));
    let Some(image) = image else {
        return Ok(Err(format!(
            "The Compose file of {} doesn't say which version it runs, and an outpost has to run the same one. Give its image a version tag.",
            core.name
        )));
    };
    let Some(url) = authentik::root_url(core) else {
        return Ok(Err(format!("{} has no ROOT_URL in its environment.", core.name)));
    };
    let Some(address) = guards::outpost_address(core).await? else {
        return Ok(Err(if core.status == "running" {
            format!(
                "The hub hasn't seen {} answer at its WireGuard address yet, where its outposts would reach it. It looks every minute. If this stays, check that its machine is connected and deploy {} again.",
                core.name, core.name
            )
        } else {
            format!(
                "{} doesn't run, and its outposts would ask it. Deploy it first.",
                core.name
            )
        }));
    };

    Ok(Ok(Core {
        image,
        address: format!("http://{address}"),
        url,
    }))
}

/// Before an outpost deploys: makes it known to Authentik and follows that one's version and
/// addresses. An outpost that worked stays as it was while its Authentik isn't proven; a new one
/// can't start without it.
pub async fn keep_current(hub: &Hub, service: &mut Service) -> laravel::Result<Option<String>> {
    let Some(outpost) = Outpost::find_for(service).await? else {
        return Ok(None);
    };
    let has_token = service.variables().get(TOKEN).is_some_and(|token| !token.is_empty());
    let told = match Service::find(outpost.authentik_id).await? {
        Some(core) => tell(hub, &core, &outpost).await?,
        None => Err("Its Authentik is gone.".to_owned()),
    };
    let (core, token) = match told {
        Ok(told) => told,
        Err(reason) if has_token => return Ok(Some(format!("! The outpost was left as it was. {reason}"))),
        Err(reason) => return Err(laravel::Error::msg(reason)),
    };

    let version = outpost::version(&core.image).map(str::to_owned);
    let line = format!("▸ Outpost {} of {}", version.as_deref().unwrap_or_default(), core.url);
    let env = service.env.as_deref().map(String::as_str).unwrap_or_default();
    let env = catalog::with_variables(env, &variables(core, token));
    update!(service { env: Some(env) }).await?;

    Ok(Some(line))
}

fn variables(core: Core, token: String) -> BTreeMap<&'static str, String> {
    BTreeMap::from([
        ("IMAGE", core.image),
        ("AUTHENTIK_URL", core.address),
        ("SIGN_IN_URL", core.url),
        (TOKEN, token),
    ])
}

async fn tell(hub: &Hub, core: &Service, outpost: &Outpost) -> laravel::Result<Result<(Core, String), String>> {
    let ready = match authentik_setup::ready(core).await? {
        Ok(ready) => ready,
        Err(reason) => return Ok(Err(reason)),
    };
    let known = match place_in(core).await? {
        Ok(known) => known,
        Err(reason) => return Ok(Err(reason)),
    };

    Ok(match keep(hub, &ready, Some(outpost)).await {
        Ok(Some(token)) => Ok((known, token)),
        Ok(None) => Err(format!("{} gave the outpost no token.", core.name)),
        Err(reason) => Err(reason),
    })
}

/// Puts every guard where the proxies are to ask for it, and leaves it where they still do.
pub async fn assign(hub: &Hub, authentik: &ReadyAuthentik) -> Result<(), String> {
    let has_outposts = !Outpost::of(authentik).await.map_err(|e| e.to_string())?.is_empty();
    // Without any, everything is on the built-in one from the start.
    if has_outposts {
        keep(hub, authentik, None).await?;
    }

    Ok(())
}

/// Makes Authentik's outposts what the hub knows of them, and answers with the token of one.
async fn keep(hub: &Hub, authentik: &ReadyAuthentik, token_of: Option<&Outpost>) -> Result<Option<String>, String> {
    authentik_setup::confirm(hub, authentik).await?;
    // Read as late as possible, and by one at a time: an older list must not undo a newer one.
    static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _turn = TURN.lock().await;
    let arguments = arguments(authentik, token_of).await.map_err(|e| e.to_string())?;

    shell()
        .await?
        .keep_outposts(
            hub,
            authentik,
            &script(include_str!("../../resources/authentik/outposts.py"), &arguments),
        )
        .await
}

async fn arguments(authentik: &ReadyAuthentik, token_of: Option<&Outpost>) -> laravel::Result<serde_json::Value> {
    let mut all = Vec::new();
    let mut by_service: BTreeMap<u64, Vec<String>> = BTreeMap::new();
    let guarded = ServiceDomain::query()
        .filter(ServiceDomain::authentik_id.eq(authentik.id))
        .get()
        .await?;
    for domain in guarded {
        let slug = authentik::slug_of_guard(&domain);
        let mut places: Vec<u64> = guards::keeper_of(&domain).await?.into_iter().collect();
        places.extend(domain.guarded_by_id.filter(|id| !places.contains(id)));
        for place in places {
            by_service.entry(place).or_default().push(slug.clone());
        }
        all.push(slug);
    }

    let mut outposts = Vec::new();
    for outpost in Outpost::of(authentik).await? {
        let server = Server::find_or_fail(outpost.server_id).await?;
        let uuid = outpost.uuid.to_string();
        outposts.push(json!({
            "uuid": uuid,
            // Names are unique there, and server names aren't here.
            "name": format!("Rizzy Hub on {} ({})", server.name, &uuid[uuid.len() - 8..]),
            "guards": by_service.remove(&outpost.service_id).unwrap_or_default(),
        }));
    }

    Ok(json!({
        "admin": authentik.admin_uuid(),
        "url": authentik::root_url(authentik),
        "guards": all,
        "embedded": by_service.remove(&authentik.id).unwrap_or_default(),
        "outposts": outposts,
        "token_of": token_of.map(|outpost| outpost.uuid.to_string()),
    }))
}

/// After a deploy: an outpost that answers takes over the guards of its server, and the outposts
/// of an Authentik follow it.
pub async fn deployed(hub: &Hub, service: &Service) -> laravel::Result<Option<String>> {
    if let Some(outpost) = Outpost::find_for(service).await? {
        return started(hub, service, outpost).await.map(Some);
    }
    if !authentik::is_authentik(service) {
        return Ok(None);
    }
    let outposts = Outpost::of(service).await?;
    if outposts.is_empty() {
        return Ok(None);
    }

    guards::verify(hub, service).await?;
    let core = match place_in(service).await? {
        Ok(core) => core,
        Err(reason) => return Ok(Some(format!("! Its outposts were left as they were. {reason}"))),
    };
    let mut report = Vec::new();
    // Its own deploy put every guard on the built-in outpost again.
    if let Ok(ready) = authentik_setup::ready(service).await?
        && let Err(error) = assign(hub, &ready).await
    {
        report.push(format!("! Its outposts didn't get their guards: {error}"));
    }
    for outpost in outposts {
        let its_service = Service::find_or_fail(outpost.service_id).await?;
        let has = its_service.variables();
        let is_current = [
            ("IMAGE", &core.image),
            ("AUTHENTIK_URL", &core.address),
            ("SIGN_IN_URL", &core.url),
        ]
        .iter()
        .all(|(name, value)| has.get(*name) == Some(*value));
        if !is_current
            && !["new", "stopped"].contains(&its_service.status.as_str())
            && outpost.state != OutpostState::Removing
        {
            deploys::start_by(
                deploys::Trigger::Hub,
                &its_service,
                deploys::Action::Deploy,
                hub.clone(),
            )
            .await?;
            report.push(format!("▸ Redeploying {} to follow it", its_service.name));
        }
    }

    Ok((!report.is_empty()).then(|| report.join("\n")))
}

async fn started(hub: &Hub, service: &Service, outpost: Outpost) -> laravel::Result<String> {
    let image = service.variables().remove("IMAGE").unwrap_or_default();
    let known = Outpost::query().filter(Outpost::id.eq(outpost.id));
    update!(known {
        version: outpost::version(&image).map(str::to_owned),
        misses: 0,
    })
    .await?;

    let deadline = tokio::time::Instant::now() + STARTS_WITHIN;
    while shell().await.map_err(laravel::Error::msg)?.answers(hub, service).await != Ok(true) {
        if tokio::time::Instant::now() >= deadline {
            return Ok(
                "! The outpost doesn't answer yet: it can't reach Authentik, or is still starting. The hub looks again every minute, and nothing asks it until then."
                    .to_owned(),
            );
        }
        task::sleep(START_POLL).await;
    }
    // The look of this minute may have found it silent meanwhile.
    answered(&Outpost::find_or_fail(outpost.id).await?, service).await?;
    guards::verify(hub, service).await?;
    let moving = guards::take_over(hub, &outpost).await?;

    Ok(match moving.is_empty() {
        true => "✓ The outpost answers".to_owned(),
        false => format!(
            "✓ The outpost answers and takes over the sign-in of {}",
            moving.join(", ")
        ),
    })
}

/// Looks at every outpost that answered before or was deployed since, and tells of the ones that
/// stopped answering, or answer again. The web server runs this every minute.
pub async fn check(hub: &Hub) -> laravel::Result<()> {
    forget_later(hub)?;
    let outposts = Outpost::query().order_by(Outpost::id.asc()).get().await?;
    task::map(outposts, AT_ONCE, async |outpost| {
        if let Err(error) = check_one(hub, &outpost).await {
            laravel::report(error);
        }
        Ok::<_, laravel::Error>(())
    })
    .await?;

    Ok(())
}

/// One whose deploy, stop or removal is under way isn't judged.
async fn check_one(hub: &Hub, outpost: &Outpost) -> laravel::Result<()> {
    let service = Service::find_or_fail(outpost.service_id).await?;
    if deploys::is_under_way(service.id).await? {
        return Ok(());
    }
    if outpost.state == OutpostState::Removing {
        // Its removal failed or was cut off, so it does its work again.
        let removing = as_is(outpost);
        return update!(removing {
            state: outpost.when_silent()
        })
        .await
        .map(drop);
    }
    if outpost.state == OutpostState::Installing && service.status != "running" {
        return Ok(());
    }

    let answer = match shell().await {
        Ok(shell) => shell.answers(hub, &service).await,
        Err(error) => Err(error),
    };
    match answer {
        Ok(true) => answered(outpost, &service).await,
        Ok(false) => missed(outpost, &service, true).await,
        Err(error) => {
            tracing::warn!(%error, service = %service.name, "Couldn't look at an outpost");
            missed(outpost, &service, false).await
        }
    }
}

fn as_is(outpost: &Outpost) -> laravel::db::Builder<Outpost> {
    Outpost::query()
        .filter(Outpost::id.eq(outpost.id))
        .filter(Outpost::state.eq(outpost.state))
}

async fn answered(outpost: &Outpost, service: &Service) -> laravel::Result<()> {
    let as_seen = as_is(outpost);
    let kept = update!(as_seen {
        state: OutpostState::Running,
        answered_at: Some(laravel::now().timestamp()),
        misses: 0,
        alerted_at: None::<Timestamp>,
    })
    .await?;
    if kept == 0 || outpost.alerted_at.is_none() {
        return Ok(());
    }
    let hosts = guarded_by(service).await?;
    let title = match outpost.answered_at {
        Some(_) => format!("{} answers again", service.name),
        None => format!("{} answers", service.name),
    };

    tell_of(
        "running",
        title,
        (!hosts.is_empty()).then(|| format!("People can sign in to {} again.", hosts.join(", "))),
    )
    .await
}

async fn missed(outpost: &Outpost, service: &Service, machine_answers: bool) -> laravel::Result<()> {
    // A machine that can't be asked is told of by the health watch, and one that somebody
    // stopped is no news.
    let is_news = machine_answers && service.status != "stopped";
    let misses = if is_news { outpost.misses + 1 } else { outpost.misses };
    let alerts = is_news && misses >= MISSES && outpost.alerted_at.is_none();
    let as_seen = as_is(outpost);
    let kept = update!(as_seen {
        state: outpost.when_silent(),
        misses,
        alerted_at: match alerts {
            true => Some(laravel::now().timestamp()),
            false => outpost.alerted_at,
        },
    })
    .await?;
    if kept == 0 || !alerts {
        return Ok(());
    }
    let hosts = guarded_by(service).await?;

    tell_of(
        "unreachable",
        format!("{} doesn't answer", service.name),
        Some(match hosts.is_empty() {
            true if outpost.answered_at.is_none() => {
                "It never answered since it was deployed. Nothing asks it until it does.".to_owned()
            }
            true => "It guards nothing right now.".to_owned(),
            false => format!("Until it does, {} answer 503: nobody can sign in.", hosts.join(", ")),
        }),
    )
    .await
}

async fn tell_of(status: &'static str, title: String, body: Option<String>) -> laravel::Result<()> {
    notifications::send(Message {
        kind: Kind::Containers,
        status,
        title,
        body,
        path: Some("/sso".to_owned()),
    })
    .await
    .map(drop)
}

/// Whether an outpost whose deploy worked doesn't answer. One that never did may still be
/// starting for a while.
pub async fn is_silent(outpost: &Outpost, service: &Service) -> laravel::Result<bool> {
    Ok(service.status == "running"
        && match outpost.state {
            OutpostState::Unreachable => true,
            OutpostState::Installing => outpost.misses >= MISSES || !deploys::follows_up(service).await?,
            OutpostState::Running | OutpostState::Removing => false,
        })
}

/// The hostnames whose proxies ask this outpost.
pub async fn guarded_by(service: &Service) -> laravel::Result<Vec<String>> {
    ServiceDomain::query()
        .filter(ServiceDomain::guarded_by_id.eq(service.id))
        .order_by(ServiceDomain::hostname.asc())
        .pluck(ServiceDomain::hostname)
        .await
}

/// Before an outpost's containers are removed: everything it guards goes back to its Authentik,
/// and every proxy has to have taken that. `Err` says why it has to stay.
pub async fn hand_back(hub: &Hub, service: &Service) -> Result<(), String> {
    let text = |error: laravel::Error| error.to_string();
    let Some(mut outpost) = Outpost::find_for(service).await.map_err(text)? else {
        return Ok(());
    };
    update!(outpost {
        state: OutpostState::Removing
    })
    .await
    .map_err(text)?;
    let authentik = Service::find_or_fail(outpost.authentik_id).await.map_err(text)?;

    let moved = guards::move_home(hub, service, &authentik).await;
    if moved.is_err() {
        // The next look says how it really is.
        let state = outpost.when_silent();
        update!(outpost { state }).await.map_err(text)?;
    }

    moved
}

/// Deletes a service from the hub. An outpost leaves its Authentik too, and its token ends with
/// that: right away in the background, or once that Authentik answers.
pub async fn delete_service(hub: &Hub, service: Service) -> laravel::Result<()> {
    let outpost = Outpost::find_for(&service).await?;
    let uuid = service.uuid;
    db::transaction(async |_| {
        if let Some(outpost) = &outpost {
            create!(OutpostRemoval {
                outpost_uuid: outpost.uuid,
                authentik_id: outpost.authentik_id,
            })
            .await?;
        }
        service.delete().await
    })
    .await?;
    container_icons::forget(hub, uuid).await;

    match outpost {
        Some(_) => forget_later(hub),
        None => Ok(()),
    }
}

/// Deletes the outposts that left the hub in their Authentik, in the background. One that can't
/// be asked now is asked again by the next `check`.
fn forget_later(hub: &Hub) -> laravel::Result<()> {
    static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    let hub = hub.clone();
    task::background(async move {
        // An Authentik that doesn't answer is waited for, longer than until the next check.
        let Ok(_turn) = TURN.try_lock() else {
            return Ok(());
        };
        for removal in OutpostRemoval::query().order_by(OutpostRemoval::id.asc()).get().await? {
            let authentik = Service::find(removal.authentik_id).await?;
            let Some(authentik) = authentik.filter(|authentik| authentik.status == "running") else {
                continue;
            };
            let script = script(
                include_str!("../../resources/authentik/forget_outpost.py"),
                &json!({ "uuid": removal.outpost_uuid.to_string() }),
            );
            let gone = match shell().await {
                Ok(shell) => shell.run(&hub, &authentik, &script).await,
                Err(error) => Err(error),
            };
            match gone {
                Ok(()) => removal.delete().await.map(drop)?,
                Err(error) => {
                    tracing::warn!(%error, outpost = %removal.outpost_uuid, "couldn't remove an outpost from Authentik");
                }
            }
        }
        Ok(())
    })
}
