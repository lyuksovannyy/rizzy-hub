//! Deploys that made containers and lost whoever ran them: the hub stopped in the middle, or their
//! machine went away. The old containers may be stopped then, and the only one that runs may still be
//! called `next.`, so such a row doesn't end before its machine has answered: `rollouts::undo` or
//! `rollouts::settle` goes on from what it holds. Nobody but the web server does this, because it
//! lives long enough.

use laravel::model::update;
use laravel::task;
use laravel::time::{Timestamp, ToSpan};
use serde::Serialize;

use crate::config::hub::Hub;
use crate::models::{Deployment, Service};
use crate::support::deploys::{self, End, Ending};
use crate::support::notifications::{self, Kind, Message};
use crate::support::operations::{self, CUT_OFF};
use crate::support::rollouts::{self, Held, Phase, Way};
use crate::support::{image_updates, rollbacks};

const UNREADABLE: &str = "The hub restarted before this finished, and can't read how far it came. Deploy it again.";

/// How long a machine may be silent before somebody hears of it, and how long what follows a good
/// deploy is caught up on. Later it would undo what the owner did since.
fn an_hour_ago() -> Timestamp {
    laravel::now().timestamp() - 1.hours()
}

/// Goes on with every deploy that nobody runs any more, in the background. For the web server, every
/// minute.
pub async fn settle_cut_off(hub: &Hub) -> laravel::Result<()> {
    let held = Deployment::query()
        .filter(Deployment::is_unfinished())
        .filter(Deployment::held.is_not_null())
        .get()
        .await?;
    for deployment in held {
        let is_let_go = deployment.runner.is_none();
        if !is_let_go && !deploys::is_cut_off(&deployment) {
            continue;
        }
        if let Some(deployment) = take_on(deployment).await? {
            task::background(go_on(deployment, is_let_go, hub.clone()))?;
        }
    }

    let good = Deployment::query()
        .filter(Deployment::action.eq("deploy"))
        .filter(Deployment::status.eq("succeeded"))
        .filter(Deployment::runner.is_not_null())
        .filter(Deployment::containers.is_not_null())
        .filter(Deployment::finished_at.ge(an_hour_ago()))
        .get()
        .await?;
    for deployment in good {
        let service = Service::find_or_fail(deployment.service_id).await?;
        let current = rollbacks::current(&service).await?;
        if !deploys::is_cut_off(&deployment)
            || current.is_none_or(|current| current.id != deployment.id)
            || deploys::unfinished(&service).await?
        {
            continue;
        }
        if let Some(deployment) = take_on(deployment).await? {
            task::background(catch_up(deployment, hub.clone()))?;
        }
    }

    Ok(())
}

/// Puts this process on the row, unless its runner showed a sign of life after `deployment` was read.
async fn take_on(mut deployment: Deployment) -> laravel::Result<Option<Deployment>> {
    let as_seen = deploys::started_by_its_runner(&deployment)
        .filter(Deployment::status.eq(deployment.status.as_str()))
        .filter(Deployment::heartbeat_at.eq(deployment.heartbeat_at));
    let taken = update!(as_seen {
        runner: Some(operations::runner()),
        heartbeat_at: laravel::now(),
    })
    .await?;
    if taken == 0 {
        return Ok(None);
    }
    deployment.refresh().await?;

    Ok(Some(deployment))
}

async fn go_on(deployment: Deployment, was_let_go: bool, hub: Hub) -> laravel::Result<()> {
    let seen = deployment.clone();
    let work = Box::pin(finish_or_undo(deployment, was_let_go, &hub));

    deploys::attended(&seen, hub.clone(), work).await
}

async fn finish_or_undo(mut deployment: Deployment, was_let_go: bool, hub: &Hub) -> laravel::Result<()> {
    let mut log = deployment.log.clone().unwrap_or_default();
    let Some(held) = rollouts::held(&deployment) else {
        let ending = Ending {
            end: End::Failed {
                reason: UNREADABLE.to_owned(),
                left: String::new(),
                still_runs: false,
            },
            service_status: Some("failed".into()),
            changed: Some(true),
        };
        deploys::record_end(deploys::owned(&deployment), &mut deployment, ending, log).await?;
        return Ok(());
    };
    if !was_let_go {
        log.push_str("▸ The hub stopped here and goes on now\n");
    }

    if deployment.cancel_requested_at.is_some() && held.phase != Phase::Commit && !held.cancelled {
        let reason = match &held.reason {
            Some(failure) => format!("Cancelled. It had failed before that: {failure}"),
            None => deploys::CANCELLED.to_owned(),
        };
        // Its runner never saw the cancel, so nothing says that an image of an update is bad.
        if held.reason.is_none()
            && let Err(error) = image_updates::blame(&deployment, None).await
        {
            tracing::error!(deployment = deployment.id, %error, "Every image of an update counts as bad");
        }
        if rollouts::call_off(&mut deployment, &reason, true).await.is_err() {
            return Ok(());
        }
    }

    let way = match held.phase {
        Phase::Prepare | Phase::Switch => Box::pin(rollouts::undo(hub, &mut deployment, log)).await?,
        Phase::Commit => Box::pin(rollouts::settle(hub, &mut deployment, log)).await?,
    };
    match way {
        Way::Ended if held.phase == Phase::Commit => follow_up(hub, &mut deployment).await,
        Way::Ended | Way::Lost => Ok(()),
        Way::LetGo => wait_longer(&mut deployment).await,
    }
}

async fn catch_up(mut deployment: Deployment, hub: Hub) -> laravel::Result<()> {
    let seen = deployment.clone();
    let work = Box::pin(async { follow_up(&hub, &mut deployment).await });

    deploys::attended(&seen, hub.clone(), work).await
}

async fn follow_up(hub: &Hub, deployment: &mut Deployment) -> laravel::Result<()> {
    let service = Service::find_or_fail(deployment.service_id).await?;

    Box::pin(deploys::follow_up(hub, &service, deployment)).await
}

/// After an hour without its machine, a deploy that stopped nothing ends, and any other one is told
/// of once. So is one whose new containers would start beside the old ones with the machine.
async fn wait_longer(deployment: &mut Deployment) -> laravel::Result<()> {
    deployment.refresh().await?;
    if deployment.runner.is_some() {
        // Somebody tries again already.
        return Ok(());
    }
    let Some(mut held) =
        rollouts::held(deployment).filter(|held| held.since.is_some_and(|since| since <= an_hour_ago()))
    else {
        return Ok(());
    };
    let service = Service::find_or_fail(deployment.service_id).await?;
    let machine = rollouts::machine_of(&service).await?;
    if held.phase == Phase::Prepare && !held.armed {
        return give_up(deployment, held, &machine).await;
    }
    if held.told {
        return Ok(());
    }

    held.told = true;
    let told = update!(deploys::owned(deployment) {
        held: rollouts::json(&held).map_err(laravel::Error::msg)?
    })
    .await?;
    if told == 1 {
        notifications::send(waits(&service, &machine, held.refusal.as_deref())).await?;
    }

    Ok(())
}

async fn give_up(deployment: &mut Deployment, held: Held, machine: &str) -> laravel::Result<()> {
    let mut log = deployment.log.clone().unwrap_or_default();
    let why = match &held.refusal {
        Some(refusal) => format!("{machine} did not let the hub undo this for an hour: {refusal}"),
        None => format!("{machine} did not answer for an hour."),
    };
    log.push_str(&format!(
        "! {why} The next deploy removes the containers this one made.\n"
    ));
    let reason = held.reason.unwrap_or_else(|| CUT_OFF.to_owned());
    let ending = Ending {
        end: match held.cancelled {
            true => End::Cancelled(deploys::sentences(&reason, rollouts::UNTOUCHED)),
            false => End::Failed {
                reason,
                left: rollouts::UNTOUCHED.to_owned(),
                still_runs: false,
            },
        },
        service_status: Some(held.status),
        changed: None,
    };
    deploys::record_end(deploys::owned(deployment), deployment, ending, log).await?;

    Ok(())
}

/// `rollouts::machine_of` for the middle of a sentence.
fn in_a_sentence(machine: &str) -> &str {
    match machine {
        "This machine" => "this machine",
        name => name,
    }
}

fn waits(service: &Service, machine: &str, refusal: Option<&str>) -> Message {
    let machine = in_a_sentence(machine);
    let (title, body) = match refusal {
        Some(refusal) => (
            format!("{}: a deploy can't end, {machine} refuses", service.name),
            format!(
                "{refusal} Clear that on the machine: it answers, but its engine refuses what the hub needs to end \
                 the deploy. The hub tries again every minute."
            ),
        ),
        None => (
            format!("{}: a deploy waits for {machine}", service.name),
            format!(
                "The hub can't finish or undo it without {machine} and tries again every minute. If the machine is \
                 gone for good, restore a backup of the service on another one, or remove the service from the hub \
                 only."
            ),
        ),
    };

    Message {
        kind: Kind::Deploys,
        status: "needs-attention",
        title,
        body: Some(body),
        path: Some(format!("/services/{}?tab=deployments", service.uuid)),
    }
}

/// The service's deploy that can't end because its machine is silent or refuses.
async fn stuck(service: &Service) -> laravel::Result<Option<(Deployment, Held)>> {
    let deployment = Deployment::query()
        .filter(Deployment::service_id.eq(service.id))
        .filter(Deployment::is_unfinished())
        .filter(Deployment::held.is_not_null())
        .first()
        .await?;

    Ok(deployment.and_then(|deployment| {
        let held = rollouts::held(&deployment).filter(|held| held.since.is_some())?;
        Some((deployment, held))
    }))
}

/// What a deploy of a service can't go on without.
#[derive(Debug, Serialize)]
pub struct WaitsFor {
    /// For the middle of a sentence.
    pub machine: String,
    /// What its engine said. `None` when the machine doesn't answer.
    pub refusal: Option<String>,
}

/// The machine a deploy of the service waits for, unless something else goes on with the service: a
/// restore on another machine.
pub async fn waits_for(service: &Service) -> laravel::Result<Option<WaitsFor>> {
    let Some((deployment, held)) = stuck(service).await? else {
        return Ok(None);
    };
    let is_leaving = Deployment::query()
        .filter(Deployment::service_id.eq(service.id))
        .filter(Deployment::id.ne(deployment.id))
        .filter(Deployment::status.is_in(["queued", "running"]))
        .exists()
        .await?;
    if is_leaving {
        return Ok(None);
    }

    Ok(Some(WaitsFor {
        machine: in_a_sentence(&rollouts::machine_of(service).await?).to_owned(),
        refusal: held.refusal,
    }))
}

/// The ID of the service's deploy that `abandon` would end.
pub(crate) async fn stuck_id(service: &Service) -> laravel::Result<Option<u64>> {
    Ok(stuck(service).await?.map(|(deployment, _)| deployment.id))
}

/// Ends a deploy that waits for its machine, and whatever waits behind it, without touching the
/// machine: the way out when that is gone for good. For what takes the service's containers over,
/// at the moment that is sure to work. Answers whether there was one. A deploy that gets on with its
/// work is not given up.
pub async fn abandon(service: &Service, reason: &str) -> laravel::Result<bool> {
    let Some((mut deployment, held)) = stuck(service).await? else {
        return Ok(false);
    };
    // It would start on the old machine the moment the other one ends.
    if let Some(mut waiting) = deploys::waiting(service.id).await? {
        let row = deploys::owned(&waiting).filter(Deployment::status.eq("waiting"));
        let end = End::Cancelled(deploys::sentences("Cancelled before it started", reason));
        let ending = Ending {
            end,
            service_status: None,
            changed: None,
        };
        deploys::record_end(row, &mut waiting, ending, String::new()).await?;
    }

    // Whoever tries it right now loses the row, and touches nothing more.
    let whoever_has_it = Deployment::query()
        .filter(Deployment::id.eq(deployment.id))
        .filter(Deployment::is_unfinished())
        .filter(Deployment::held.is_not_null());
    let is_untouched = held.phase == Phase::Prepare;
    let ending = Ending {
        end: End::GivenUp(reason.to_owned()),
        service_status: Some(match is_untouched {
            true => held.status,
            false => "failed".into(),
        }),
        changed: Some(!is_untouched),
    };
    let log = deployment.log.clone().unwrap_or_default();

    deploys::record_end(whoever_has_it, &mut deployment, ending, log).await
}
