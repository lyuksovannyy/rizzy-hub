//! Taking a proxy away without losing a name: every service's name is served by another proxy and
//! the DNS servers lead there before the old one stops. The proxy is claimed for as long as that
//! takes, so nothing new goes to it.

use std::time::Duration;

use hub_ops::OpsError;
use laravel::db::Builder;
use laravel::model::update;
use laravel::task;

use crate::config::hub::Hub;
use crate::models::{Proxy, Server};
use crate::support::operations::{self, BEAT};
use crate::support::{proxies, routing};

/// What becomes of the Traefik that runs there.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// Its server answers, so it is stopped.
    Stop,
    /// Its server is gone for good.
    Forget,
}

/// Moves the names of `proxy` to other proxies and takes it away. Answers with what happened, one
/// line each, and whether any of it failed. What moved until something held it back stays moved.
pub async fn remove(hub: &Hub, proxy: &Proxy, way: Way) -> laravel::Result<(String, bool)> {
    let (hub, id) = (hub.clone(), proxy.id);

    // A task of its own, so someone leaving the page doesn't leave the names halfway.
    task::spawn(async move {
        let Some(remover) = claim(id).await? else {
            return Ok(("This proxy is being removed already.".to_owned(), true));
        };
        let beat = async || {
            let row = owned(id, &remover);
            update!(row {
                remover_seen_at: laravel::now()
            })
            .await
            .map(drop)
        };
        let work = take_away(&hub, id, &remover, way);
        let outcome = operations::alive(Some(remover.clone()), BEAT, beat, work).await;

        // It is still there when something held it back.
        let row = owned(id, &remover);
        update!(row {
            remover: None,
            remover_seen_at: None,
        })
        .await?;
        outcome
    })
    .await?
}

fn owned(id: u64, remover: &str) -> Builder<Proxy> {
    Proxy::query()
        .filter(Proxy::id.eq(id))
        .filter(Proxy::remover.eq(remover))
}

/// `None` when somebody else is removing it.
async fn claim(id: u64) -> laravel::Result<Option<String>> {
    let proxy = Proxy::find_or_fail(id).await?;
    if proxies::is_leaving(&proxy) {
        return Ok(None);
    }
    let remover = operations::runner();
    let row = Proxy::query().filter(Proxy::id.eq(id));
    let row = match proxy.remover {
        None => row.filter(Proxy::remover.is_null()),
        Some(cut_off) => row.filter(Proxy::remover.eq(cut_off)),
    };
    let claimed = update!(row {
        remover: Some(remover.clone()),
        remover_seen_at: laravel::now(),
    })
    .await?;

    Ok((claimed == 1).then_some(remover))
}

async fn take_away(hub: &Hub, id: u64, remover: &str, way: Way) -> laravel::Result<(String, bool)> {
    let leaving = Proxy::find_or_fail(id).await?;
    let server = Server::find_or_fail(leaving.server_id).await?;
    let (owned, name) = (owned(id, remover), server.name.clone());
    let moved = routing::rehome(hub, &leaving, &owned).await?;
    let mut said = moved.said;

    // The names are served at both places until everybody asks at the new one...
    let mut missed = Vec::new();
    if moved.local {
        let told = proxies::sync_dns_servers(hub, Some(id)).await?;
        if way == Way::Stop && told.asked > 0 {
            task::sleep(Duration::from_secs(hub.name_move_seconds.into())).await;
        }
        missed = told.missed;
    }
    if let Some(reason) = moved.held_by {
        // It stays, but not with names that others serve: a sign-in changed over there would
        // never reach it.
        if way == Way::Stop
            && !said.is_empty()
            && let Err(error) = proxies::sync(hub, &mut leaving.clone()).await?
        {
            missed.push(format!(
                "The proxy on {} didn't update and may still serve what moved: {error}",
                server.name
            ));
        }
        said.insert(0, reason);
        said.extend(missed);
        return Ok((said.join("\n"), true));
    }

    // No push may come after it is stopped: that would install it again.
    let (hub, owned) = (hub.clone(), owned.clone());
    let ended = proxies::in_turn(id, |_| async move {
        if let Err(lost) = operations::still_owned(&owned).await {
            return Ok(Err(lost));
        }
        if way == Way::Stop
            && let Err(error) = hub_ops::proxy::Proxy::remove(&server.ssh(&hub)).await
        {
            return couldnt_stop(leaving, &error).await.map(Err);
        }
        // Whoever was adding a name when the proxy was claimed has it by now.
        let late = routing::rehome(&hub, &leaving, &owned).await?;
        if let Some(reason) = late.held_by {
            let mut leaving = leaving;
            update!(leaving {
                status: "failed",
                status_detail: Some(reason.clone()),
            })
            .await?;
            return Ok(Err(reason));
        }

        Ok(Ok((late.said, proxies::forget(&hub, leaving).await?)))
    })
    .await?
    .and_then(|ended| ended);

    Ok(match ended {
        Ok((late, missed)) => {
            said.insert(
                0,
                match way {
                    Way::Stop => "Proxy removed.".to_owned(),
                    Way::Forget => format!("The proxy on {name} is forgotten."),
                },
            );
            said.extend(late);
            let failed = !missed.is_empty();
            said.extend(missed);
            (said.join("\n"), failed)
        }
        Err(error) => {
            said.extend(missed);
            said.push(error);
            (said.join("\n"), true)
        }
    })
}

async fn couldnt_stop(mut proxy: Proxy, error: &OpsError) -> laravel::Result<String> {
    let error = format!("Couldn't stop Traefik: {error}");
    // The list offers to forget a proxy only once something about it failed.
    update!(proxy {
        status: "failed",
        status_detail: Some(error.clone()),
    })
    .await?;

    Ok(format!(
        "{error}\nIf that server is gone for good, choose Forget in the proxy's menu."
    ))
}
