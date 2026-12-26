//! Authentik's setup, which cannot be half done. The hub creates Authentik's admin once, while
//! it sets Authentik up, and reads it back; only then is the setup ready. Anything short of
//! that is incomplete: nothing new may be connected, and there is no way to add or reset an
//! admin afterwards. Authentik's own akadmin is deactivated before the setup counts as ready, so
//! the proven admin is the only one.
//!
//! ```text
//! installing → creating admin → verifying → ready ⇄ suspended
//!      └──────────────┴─────────────┴→ incomplete → (finish, while nobody uses it) creating admin
//! ```
//!
//! Authentik itself remembers that its setup was completed. A hub restored from a backup made
//! before that takes the proven admin over again, and changes nothing in Authentik.
//!
//! `ReadyAuthentik` is the proof the rest of the hub works with. Only `ready` hands one out, and
//! everything that connects an app or a domain to Authentik asks for one.

use std::ops::Deref;

use laravel::model::{create, update};
use laravel::str::{random, uuid7};
use laravel::task;
use laravel::time::ToSpan;
use serde::Serialize;

use crate::config::hub::Hub;
use crate::models::{AuthentikSetup, Deployment, PendingAdmin, Service, SetupState, User};
use crate::support::authentik_shell::{Completion, Identity, ProvenAdmin, in_a_line, retry, shell};
use crate::support::operations::{self, BEAT, runner};
use crate::support::{authentik, deploys, sso_wiring};

/// An Authentik whose admin the hub made during setup and read back. It can't be built outside
/// this module, so code that takes one can't skip the check.
#[derive(Debug, Clone)]
pub struct ReadyAuthentik {
    service: Service,
    admin_uuid: String,
}

impl ReadyAuthentik {
    /// Authentik's own id of the admin the hub proved.
    pub fn admin_uuid(&self) -> &str {
        &self.admin_uuid
    }
}

impl Deref for ReadyAuthentik {
    type Target = Service;

    fn deref(&self) -> &Service {
        &self.service
    }
}

/// The only way to a `ReadyAuthentik`. `Err` says why nothing can be connected to it.
pub async fn ready(service: &Service) -> laravel::Result<Result<ReadyAuthentik, String>> {
    if !authentik::is_authentik(service) {
        return Ok(Err(format!("{} is not an Authentik install.", service.name)));
    }
    if deploys::being_removed(service).await? {
        return Ok(Err(format!(
            "Nothing new can be connected to {}: it is being removed.",
            service.name
        )));
    }
    let setup = AuthentikSetup::of(service).await?;

    Ok(match (setup.state, setup.admin_uuid) {
        (SetupState::Ready, Some(admin_uuid)) => Ok(ReadyAuthentik {
            service: service.clone(),
            admin_uuid,
        }),
        (state, _) => Err(format!(
            "Nothing new can be connected to {}: {} See Single sign-on.",
            service.name,
            match state {
                SetupState::Installing | SetupState::CreatingAdmin | SetupState::Verifying =>
                    "its setup is still running.",
                SetupState::Suspended => "it is no longer as the hub set it up.",
                SetupState::Incomplete | SetupState::Ready => "its setup is incomplete.",
            }
        )),
    })
}

/// Whether an Authentik that may still be starting is waited for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Patience {
    Wait,
    AskOnce,
}

/// Asks Authentik itself whether it is still the one that was proven, right before something is
/// pushed into it. If it isn't, the setup is suspended. Waits for one that is starting.
pub async fn confirm(hub: &Hub, authentik: &ReadyAuthentik) -> Result<(), String> {
    confirm_with(hub, authentik, Patience::Wait).await
}

/// `confirm` without waiting, before an app is told to sign in through it: one that doesn't
/// answer now counts as not proven.
pub async fn confirm_now(hub: &Hub, authentik: &ReadyAuthentik) -> Result<(), String> {
    confirm_with(hub, authentik, Patience::AskOnce).await
}

async fn confirm_with(hub: &Hub, authentik: &ReadyAuthentik, patience: Patience) -> Result<(), String> {
    ready(authentik).await.map_err(|e| e.to_string())??;
    let setup = AuthentikSetup::of(authentik).await.map_err(|e| e.to_string())?;

    recheck(hub, authentik, setup, patience).await
}

async fn recheck(hub: &Hub, authentik: &Service, mut setup: AuthentikSetup, patience: Patience) -> Result<(), String> {
    let Some(admin_uuid) = setup.admin_uuid.clone() else {
        return Err("The hub has no proven admin for it.".into());
    };

    let shell = shell().await?;
    let identity = match patience {
        Patience::Wait => retry(|| shell.identify(hub, authentik, &admin_uuid)).await?,
        Patience::AskOnce => shell
            .identify(hub, authentik, &admin_uuid)
            .await
            .map_err(|error| in_a_line(&error))?,
    };
    let (state, failure) = match identity {
        Identity::Same => (SetupState::Ready, None),
        Identity::Different(reason) => (SetupState::Suspended, Some(reason)),
    };
    if setup.state != state {
        let unchanged = current(&setup);
        update!(unchanged {
            state,
            failure: failure.clone(),
        })
        .await
        .map_err(|e| e.to_string())?;
        setup.refresh().await.map_err(|e| e.to_string())?;
    }

    match failure {
        Some(reason) => Err(format!("It is no longer as the hub set it up: {reason}")),
        None if setup.state == SetupState::Ready && setup.admin_uuid.as_ref() == Some(&admin_uuid) => Ok(()),
        None => Err("Its setup changed meanwhile.".into()),
    }
}

/// Records the setup of a service being created for Authentik, in the same transaction: a page
/// that meets the service without it would take it for one written by hand.
pub async fn begin(authentik: &Service, admin: PendingAdmin) -> laravel::Result<AuthentikSetup> {
    create!(AuthentikSetup {
        service: authentik,
        attempt: uuid7(),
        state: SetupState::Installing,
        nonce: random(40),
        user_id: admin.user_id,
        pending_admin: Some(&admin),
    })
    .await
}

/// Finishes a setup that never ended, in the background. `Err` says why it can't be.
pub async fn finish(hub: &Hub, authentik: &Service, admin: PendingAdmin) -> laravel::Result<Result<(), String>> {
    let mut setup = settle(authentik).await?;
    if setup.state != SetupState::Incomplete {
        return Ok(Err(format!("{}'s setup can't be finished from here.", authentik.name)));
    }

    let incomplete = current(&setup);
    let taken = update!(incomplete {
        attempt: uuid7(),
        state: SetupState::CreatingAdmin,
        user_id: admin.user_id,
        pending_admin: Some(&admin),
        failure: None,
        runner: Some(runner()),
        heartbeat_at: laravel::now(),
    })
    .await?;
    if taken == 0 {
        return Ok(Err(format!("{}'s setup is already running.", authentik.name)));
    }
    setup.refresh().await?;

    let (hub, authentik) = (hub.clone(), authentik.clone());
    task::background(async move {
        if prove(&hub, &authentik, setup).await?.is_ok()
            && let Ok(ready) = ready(&authentik).await?
        {
            sso_wiring::ready(&hub, &ready).await?;
        }
        Ok(())
    })?;

    Ok(Ok(()))
}

/// After a deploy of Authentik: the first one goes on with the setup, a later one checks that
/// it is still the Authentik that was proven. Returns a line for the deploy log.
pub async fn deployed(hub: &Hub, authentik: &Service) -> laravel::Result<Option<String>> {
    let setup = settle(authentik).await?;

    let outcome = match setup.state {
        SetupState::Installing => prove(hub, authentik, setup).await?,
        SetupState::Ready | SetupState::Suspended => recheck(hub, authentik, setup, Patience::Wait)
            .await
            .map(|()| "the admin made during setup is still its admin.".to_owned()),
        SetupState::Incomplete => match take_back(hub, authentik, &setup).await? {
            Ok(Completion::By(admin)) => Ok(taken_back(&admin)),
            Ok(Completion::Never | Completion::Lost) => return Ok(None),
            Err(error) => Err(error),
        },
        SetupState::CreatingAdmin | SetupState::Verifying => return Ok(None),
    };

    Ok(Some(match outcome {
        Ok(done) => format!("✓ Authentik setup: {done}"),
        Err(error) => format!("! Authentik setup: {error}"),
    }))
}

/// Creates the admin, reads it back and retires akadmin. The typed password is forgotten however this ends.
async fn prove(hub: &Hub, authentik: &Service, mut setup: AuthentikSetup) -> laravel::Result<Result<String, String>> {
    let Some(admin) = setup.pending_admin.as_deref().cloned() else {
        return fail(&mut setup, "The admin account was not kept.").await.map(Err);
    };
    let (id, attempt) = (setup.id, setup.attempt);
    let runner = setup.runner.get_or_insert_with(runner).clone();
    let beat = || async move {
        let running = AuthentikSetup::query()
            .filter(AuthentikSetup::id.eq(id))
            .filter(AuthentikSetup::attempt.eq(attempt));
        update!(running {
            heartbeat_at: laravel::now()
        })
        .await
        .map(drop)
    };

    let work = make_admin(hub, authentik, &mut setup, &admin);
    match operations::alive(Some(runner), BEAT, beat, work).await? {
        Ok(done) => Ok(Ok(done)),
        // The setup is another attempt's now, and how that one ends is not for this one to say.
        Err(error) if error == GIVEN_UP => Ok(Err(error)),
        Err(error) => fail(&mut setup, &error).await.map(Err),
    }
}

const GIVEN_UP: &str = "This attempt was given up meanwhile.";

async fn make_admin(
    hub: &Hub,
    authentik: &Service,
    setup: &mut AuthentikSetup,
    admin: &PendingAdmin,
) -> laravel::Result<Result<String, String>> {
    let shell = match shell().await {
        Ok(shell) => shell,
        Err(error) => return Ok(Err(error)),
    };
    let (nonce, attempt) = (setup.nonce.clone(), setup.attempt);

    if !advance(setup, SetupState::CreatingAdmin).await? {
        return Ok(Err(GIVEN_UP.into()));
    }
    if let Err(error) = shell.started(hub, authentik).await {
        return Ok(Err(error));
    }
    match shell.completed(hub, authentik, &nonce).await {
        Ok(Completion::Never) => {}
        Ok(Completion::By(admin)) => {
            let done = taken_back(&admin);
            return Ok(if complete_again(setup, admin).await? {
                Ok(done)
            } else {
                Err(GIVEN_UP.into())
            });
        }
        Ok(Completion::Lost) => {
            return Ok(Err(
                "Its setup was completed before, but the admin made then is no longer there or no longer an admin."
                    .into(),
            ));
        }
        Err(error) => return Ok(Err(error)),
    }
    match shell.is_pristine(hub, authentik, &nonce).await {
        Ok(true) => {}
        Ok(false) => {
            return Ok(Err(
                "It already has accounts the hub didn't make, so the hub can't add an admin.".into(),
            ));
        }
        Err(error) => return Ok(Err(error)),
    }
    if let Err(error) = shell.create_admin(hub, authentik, admin, &nonce, attempt).await {
        return Ok(Err(error));
    }

    if !advance(setup, SetupState::Verifying).await? {
        return Ok(Err(GIVEN_UP.into()));
    }
    let admin_uuid = match shell.verify_admin(hub, authentik, admin, &nonce).await {
        Ok(uuid) if !uuid.trim().is_empty() => uuid,
        Ok(_) => return Ok(Err("Authentik didn't say which account it made.".into())),
        Err(error) => return Ok(Err(error)),
    };
    if let Err(error) = shell.retire_akadmin(hub, authentik, &admin_uuid).await {
        return Ok(Err(error));
    }

    let done = format!("{} can sign in and is an admin.", admin.username);
    Ok(
        if complete(setup, admin_uuid, admin.username.clone(), setup.user_id).await? {
            Ok(done)
        } else {
            Err(GIVEN_UP.into())
        },
    )
}

/// `complete` for an admin that was proven before. The account that asks now needn't be the one that
/// made it, and only that one is the same person: without its mark, nobody is taken for the admin.
async fn complete_again(setup: &AuthentikSetup, admin: ProvenAdmin) -> laravel::Result<bool> {
    let asks = match setup.user_id {
        Some(id) => User::find(id).await?,
        None => None,
    };
    let made_it = asks.filter(|user| admin.made_by == Some(user.uuid.to_string()));

    complete(setup, admin.uuid, admin.username, made_it.map(|user| user.id)).await
}

/// Moves the setup to `Ready`, unless somebody else moved it on. `user_id` is the hub account whose
/// person the admin is.
async fn complete(
    setup: &AuthentikSetup,
    admin_uuid: String,
    admin_username: String,
    user_id: Option<u64>,
) -> laravel::Result<bool> {
    let unchanged = current(setup);
    let completed = update!(unchanged {
        state: SetupState::Ready,
        pending_admin: None,
        admin_uuid: Some(admin_uuid),
        admin_username: Some(admin_username),
        user_id,
        verified_at: laravel::now(),
        wiring_due: true,
        failure: None,
        runner: None,
        heartbeat_at: None,
    })
    .await?;

    Ok(completed == 1)
}

/// Asks an Authentik whose setup the hub holds for incomplete whether it was completed, and
/// takes the admin proven then over again.
async fn take_back(
    hub: &Hub,
    authentik: &Service,
    setup: &AuthentikSetup,
) -> laravel::Result<Result<Completion, String>> {
    let found = match shell().await {
        Ok(shell) => shell.completed(hub, authentik, &setup.nonce).await,
        Err(error) => Err(error),
    };
    if let Ok(Completion::By(admin)) = &found
        && !complete_again(setup, admin.clone()).await?
    {
        return Ok(Err("Its setup changed meanwhile.".into()));
    }

    Ok(found)
}

fn taken_back(admin: &ProvenAdmin) -> String {
    format!(
        "it was completed before, and {} is still its admin. Nothing was changed in it.",
        admin.username
    )
}

/// This setup's row as long as nobody moved it on.
fn current(setup: &AuthentikSetup) -> laravel::db::Builder<AuthentikSetup> {
    AuthentikSetup::query()
        .filter(AuthentikSetup::id.eq(setup.id))
        .filter(AuthentikSetup::attempt.eq(setup.attempt))
        .filter(AuthentikSetup::state.eq(setup.state))
}

/// Moves this attempt on. `setup` stays what this attempt last wrote when it lost the setup to
/// another one, so nothing it does later can match that one's row.
async fn advance(setup: &mut AuthentikSetup, to: SetupState) -> laravel::Result<bool> {
    if setup.state == to {
        return Ok(true);
    }
    let unchanged = current(setup);
    let moved = update!(unchanged {
        state: to,
        runner: setup.runner.clone(),
        heartbeat_at: laravel::now(),
    })
    .await?;
    if moved == 1 {
        setup.state = to;
    }

    Ok(moved == 1)
}

/// Ends the attempt as incomplete, unless another one took over.
async fn fail(setup: &mut AuthentikSetup, reason: &str) -> laravel::Result<String> {
    let unchanged = current(setup);
    update!(unchanged {
        state: SetupState::Incomplete,
        pending_admin: None,
        failure: Some(reason.to_owned()),
        runner: None,
        heartbeat_at: None,
    })
    .await?;
    setup.refresh().await?;

    Ok(reason.to_owned())
}

/// The setup as it stands. One whose deploy failed, or whose hub process stopped halfway, is
/// incomplete from here on.
pub async fn settle(authentik: &Service) -> laravel::Result<AuthentikSetup> {
    authentik::forget_first_admin(&mut authentik.clone()).await?;
    let mut setup = AuthentikSetup::of(authentik).await?;

    match setup.state {
        SetupState::Installing => {
            if let Some(reason) = install_ended(authentik, &setup).await? {
                fail(&mut setup, reason).await?;
            }
        }
        SetupState::CreatingAdmin | SetupState::Verifying
            if operations::is_cut_off(setup.runner.as_deref(), setup.heartbeat_at, setup.updated_at) =>
        {
            fail(&mut setup, "The hub restarted before the admin account was confirmed.").await?;
        }
        _ => {}
    }

    Ok(setup)
}

/// Settles every setup that hasn't ended, so one that was cut off loses its typed password even
/// when nobody opens a page. For the scheduler.
pub async fn settle_unfinished() -> laravel::Result<()> {
    let unfinished = AuthentikSetup::query()
        .filter(AuthentikSetup::state.is_in([SetupState::Installing, SetupState::CreatingAdmin, SetupState::Verifying]))
        .get()
        .await?;

    for setup in unfinished {
        if let Some(authentik) = Service::find(setup.service_id).await? {
            settle(&authentik).await?;
        }
    }

    Ok(())
}

/// How long the install may take from the setup's row to the first deploy: DNS records and
/// proxies come in between.
const DEPLOY_STARTS_WITHIN_MINUTES: i64 = 10;

/// Why the first deploy no longer leads to the admin, if it doesn't. A deploy that succeeded
/// goes on with the setup itself, so its hub process has to be there still.
async fn install_ended(authentik: &Service, setup: &AuthentikSetup) -> laravel::Result<Option<&'static str>> {
    deploys::recover().await?;

    let deploys = Deployment::query()
        .filter(Deployment::service_id.eq(authentik.id))
        .filter(Deployment::action.eq("deploy"))
        .order_by(Deployment::id.desc())
        .get()
        .await?;
    if deploys
        .iter()
        .any(|deploy| matches!(deploy.status.as_str(), "failed" | "cancelled"))
    {
        return Ok(Some(
            "Its first deploy did not finish. Deploy it again until it runs, then finish the setup.",
        ));
    }

    Ok(match deploys.first() {
        None if setup.updated_at < laravel::now().timestamp() - DEPLOY_STARTS_WITHIN_MINUTES.minutes() => {
            Some("Its first deploy never started. Deploy it, then finish the setup.")
        }
        Some(last)
            if !last.is_active()
                && operations::is_cut_off(last.runner.as_deref(), last.heartbeat_at, last.updated_at) =>
        {
            Some("The hub restarted before it made the admin account.")
        }
        _ => None,
    })
}

/// What the owner can do about an incomplete setup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "step", content = "reason", rename_all = "snake_case")]
pub enum NextStep {
    /// Nobody uses it yet, so the hub may still make its admin.
    Finish,
    /// Its setup was completed before the hub was restored from an older backup. The hub knows
    /// again.
    Done,
    /// People already have accounts in it: only a fresh Authentik can be set up.
    StartOver,
    /// Authentik couldn't be asked; why, in words.
    Unknown(String),
}

/// Asks Authentik whether anyone uses it already. Slow: it runs a command on its machine.
pub async fn next_step(hub: &Hub, authentik: &Service) -> laravel::Result<NextStep> {
    let setup = AuthentikSetup::of(authentik).await?;
    match take_back(hub, authentik, &setup).await? {
        Ok(Completion::Never) => {}
        Ok(Completion::By(_)) => return Ok(NextStep::Done),
        Ok(Completion::Lost) => return Ok(NextStep::StartOver),
        Err(error) => return Ok(NextStep::Unknown(error)),
    }
    let pristine = match shell().await {
        Ok(shell) => shell.is_pristine(hub, authentik, &setup.nonce).await,
        Err(error) => Err(error),
    };

    Ok(match pristine {
        Ok(true) => NextStep::Finish,
        Ok(false) => NextStep::StartOver,
        Err(error) => NextStep::Unknown(error),
    })
}
