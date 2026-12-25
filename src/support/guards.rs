//! Where the proxies may ask whether a guarded domain's visitor is signed in. Whatever answers
//! there decides who gets in, so the address is written down only once the hub saw Authentik's
//! own web server on it, and dropped, from the proxies first, before a deploy or a stop leaves
//! it to anything else. A guard without an address answers 503, and so does one whose Authentik
//! can't be looked at: `reopen` lets people in again once it can.

use std::net::SocketAddrV4;

use hub_ops::outpost;
use laravel::model::update;

use crate::config::hub::Hub;
use crate::models::{AuthentikSetup, Service, ServiceDomain};
use crate::support::authentik_shell::shell;
use crate::support::deploys::Action;
use crate::support::proxies;

/// Where Traefik reaches Authentik's embedded outpost, as last verified.
pub async fn outpost_address(authentik: &Service) -> laravel::Result<Option<SocketAddrV4>> {
    let setup = AuthentikSetup::find_for(authentik).await?;

    Ok(setup.and_then(|setup| setup.outpost?.parse().ok()))
}

/// Looks where Authentik's web server listens and remembers it. Nothing there, something else
/// there or no way to look: each takes the address away. Only a deploy that is under way leaves
/// what is known, because `close_before` decided about that one.
pub async fn verify(hub: &Hub, authentik: &Service) -> laravel::Result<Option<SocketAddrV4>> {
    // The revision is read before the status: a deploy that starts in between and gives the
    // address up changes both, and then this look counts for nothing.
    let Some(setup) = AuthentikSetup::find_for(authentik).await? else {
        return Ok(None);
    };
    let deploying = Service::find(authentik.id)
        .await?
        .is_some_and(|authentik| authentik.status == "deploying");
    if deploying {
        return outpost_address(authentik).await;
    }

    let seen = match shell().await {
        Ok(shell) => shell.outpost(hub, authentik).await,
        Err(error) => Err(error),
    };
    let seen = seen.unwrap_or_else(|error| {
        tracing::warn!(%error, service = %authentik.name, "Couldn't look for Authentik's web server; the domains it guards stay closed");
        None
    });
    let seen = seen.map(|address| address.to_string());
    if seen != setup.outpost {
        record(&setup, seen).await?;
    }

    outpost_address(authentik).await
}

/// Looks again for every Authentik whose guarded domains are closed, and opens them to people
/// who sign in once its web server is seen. The web server runs this every minute.
pub async fn reopen(hub: &Hub) -> laravel::Result<()> {
    let closed = AuthentikSetup::query()
        .filter(AuthentikSetup::outpost.is_null())
        .get()
        .await?;

    for setup in closed {
        let guards = ServiceDomain::query()
            .filter(ServiceDomain::authentik_id.eq(setup.service_id))
            .exists()
            .await?;
        if !guards {
            continue;
        }
        if let Some(authentik) = Service::find(setup.service_id).await?
            && verify(hub, &authentik).await?.is_some()
            && let Err(error) = proxies::sync_guarded_by(hub, &authentik).await?
        {
            tracing::warn!(%error, service = %authentik.name, "A proxy didn't take its guarded domains back");
        }
    }

    Ok(())
}

/// `verify` for every Authentik that guards a domain on this proxy.
pub async fn verify_on(hub: &Hub, proxy_id: u64) -> laravel::Result<()> {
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
            verify(hub, &authentik).await?;
        }
    }

    Ok(())
}

/// Before a deploy or a stop of `service`: closes the domains it guards if that takes
/// Authentik's web server away from where the proxies ask, and refuses to put anything where
/// they ask another Authentik. `Err` says why nothing may be changed yet.
pub async fn close_before(hub: &Hub, service: &Service, action: Action) -> Result<(), String> {
    let stack = match action {
        Action::Stop => None,
        // A Compose file that can't be read fails the deploy next and replaces nothing...
        Action::Deploy => match service.stack() {
            Ok(mut stack) => {
                if let Some(address) = proxies::upstream(service).await.map_err(|e| e.to_string())? {
                    stack.bind_ports_to(address);
                }
                Some(stack)
            }
            Err(_) => return Ok(()),
        },
        Action::Remove { .. } => return Ok(()),
    };

    if let Some(stack) = &stack {
        refuse_taking(service, stack).await?;
    }
    let Some(setup) = AuthentikSetup::find_for(service).await.map_err(|e| e.to_string())? else {
        return Ok(());
    };
    let address = setup.outpost.as_deref().and_then(|address| address.parse().ok());
    if let (Some(stack), Some(address)) = (&stack, address)
        && outpost::is_served_by(stack, address)
    {
        return Ok(());
    }

    forget(&setup).await.map_err(|e| e.to_string())?;
    proxies::sync_guarded_by(hub, service)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|error| {
            format!(
                "Domains ask {} for their sign-in, and a proxy couldn't be told to close them first: {error}\n\
                 Nothing was changed. Take the sign-in off those domains, or try again when the proxy answers.",
                service.name
            )
        })
}

/// Another Authentik's address is not for this service, also while that one is down: whatever
/// answers there lets people into what it guards.
async fn refuse_taking(service: &Service, stack: &hub_ops::Stack) -> Result<(), String> {
    let Some(machine) = proxies::upstream(service).await.map_err(|e| e.to_string())? else {
        return Ok(());
    };
    let known = AuthentikSetup::query()
        .filter(AuthentikSetup::outpost.is_not_null())
        .filter(AuthentikSetup::service_id.ne(service.id))
        .get()
        .await
        .map_err(|e| e.to_string())?;

    for setup in known {
        let Some(address) = setup.outpost.and_then(|address| address.parse::<SocketAddrV4>().ok()) else {
            continue;
        };
        if *address.ip() == machine && outpost::is_taken_by(stack, address) {
            let authentik = Service::find_or_fail(setup.service_id)
                .await
                .map_err(|e| e.to_string())?;
            return Err(format!(
                "Port {} on this machine is where the proxies ask {} who is signed in. Pick another port, or stop {} first.",
                address.port(),
                authentik.name,
                authentik.name
            ));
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
