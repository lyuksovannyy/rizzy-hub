//! The trip to a sign-in provider and back. A guest signs in with it; an unlocked account links
//! itself with it (`sso_identities::store` starts that one). Both come back to the same address.

use laravel::auth::Auth;
use laravel::config::Section;
use laravel::inertia::{self, HttpResponse};
use laravel::model::update;
use laravel::prelude::*;
use laravel::str::Uuid;
use serde::{Deserialize, Serialize};

use crate::config::hub::Hub;
use crate::http::handlers::{home, sso_enforcements, sso_identities};
use crate::models::{SsoIdentity, SsoProvider, User};
use crate::support::oidc::{self, Flow, Registration};
use crate::support::unlock;

const PENDING: &str = "sso.pending";
/// How long the provider's page may stay open, in seconds.
const PATIENCE: i64 = 10 * 60;
const STALE: &str = "That sign-in was already used or has expired. Start again.";

#[derive(Serialize, Deserialize)]
struct Pending {
    provider: Uuid,
    /// How the provider was set up when the trip began. An answer counts for nothing else.
    registration: String,
    /// The account to link, or nobody for a sign-in.
    link: Option<u64>,
    started_at: i64,
    flow: Flow,
}

/// What the provider puts on the address it sends people back to.
#[laravel::query]
pub struct Answer {
    state: Option<String>,
    code: Option<String>,
    error: Option<String>,
    iss: Option<String>,
}

/// Sends a guest to the provider.
pub async fn create(session: Session, mut provider: SsoProvider) -> laravel::Result<Response> {
    if !provider.enabled {
        return refuse("/login", "That sign-in option is turned off.");
    }

    match leave(&session, &mut provider, None).await? {
        Ok(response) => Ok(response.into_response()),
        Err(error) => {
            tracing::warn!(provider = %provider.name, "couldn't start a sign-in: {error}");
            refuse(
                "/login",
                format!(
                    "{} can't sign anyone in right now. The hub's log has the reason. {}",
                    provider.name,
                    instead().await?
                ),
            )
        }
    }
}

/// Remembers the trip in the session and answers with the way to the provider.
pub async fn leave(
    session: &Session,
    provider: &mut SsoProvider,
    link: Option<&User>,
) -> laravel::Result<Result<HttpResponse, oidc::Error>> {
    if provider.client_secret.reveal().is_none() {
        return Ok(Err(oidc::Error::Secret));
    }
    let discovery = match provider.current_discovery().await? {
        Ok(discovery) => discovery,
        Err(error) => return Ok(Err(error)),
    };
    let flow = Flow::start();
    let url = match flow.authorize_url(&discovery, &provider.client_id, &provider.scopes) {
        Ok(url) => url,
        Err(error) => return Ok(Err(error)),
    };
    session.put(
        PENDING,
        &Pending {
            provider: provider.uuid,
            registration: provider.registration(),
            link: link.map(|user| user.id),
            started_at: laravel::now().timestamp().as_second(),
            flow,
        },
    );

    Ok(Ok(inertia::location(url)?))
}

/// Where the provider sends people back. Outside the guest group: someone linking is signed in.
pub async fn store(
    auth: Auth<User>,
    hub: Section<Hub>,
    session: Session,
    Query(answer): Query<Answer>,
    request: Request,
) -> laravel::Result<Response> {
    let user = auth.user().await?;
    let start = if user.is_some() { "/" } else { "/login" };

    // Taken out before anything else, so each trip ends once, however it ends.
    let Some(pending) = session.pull::<Pending>(PENDING) else {
        return refuse(start, STALE);
    };
    let expired = laravel::now().timestamp().as_second() >= pending.started_at + PATIENCE;
    if expired || answer.state.as_deref() != Some(pending.flow.state.as_str()) {
        return refuse(start, STALE);
    }

    let start = if pending.link.is_some() {
        sso_identities::PAGE
    } else {
        start
    };
    let provider = SsoProvider::query()
        .filter(SsoProvider::uuid.eq(pending.provider))
        .filter(SsoProvider::enabled.eq(true))
        .first()
        .await?;
    let Some(mut provider) = provider else {
        return refuse(start, "That sign-in option is turned off.");
    };

    if provider.registration() != pending.registration {
        return refuse(start, changed(&provider));
    }

    let linking = match (pending.link, user) {
        (None, None) => None,
        (None, Some(_)) => return refuse(start, "You're already signed in. Log out to use another account."),
        (Some(id), Some(user)) if user.id == id && unlock::is_active(&session, &request, &hub) => Some(user),
        (Some(_), _) => {
            return refuse(
                start,
                "Full access locked before the account was linked. Unlock and link it again.",
            );
        }
    };

    if let Some(error) = &answer.error {
        tracing::info!(provider = %provider.name, ?error, "the provider refused a sign-in");
        return refuse(start, format!("{} didn't sign you in.", provider.name));
    }

    let person = match arrive(&mut provider, &pending.flow, &answer).await? {
        Ok(person) => person,
        Err(error) => {
            tracing::warn!(provider = %provider.name, "a sign-in failed: {error}");
            // Guests get no details: the reason can name the hub's own addresses and settings.
            return refuse(
                start,
                match linking {
                    Some(_) => error.to_string(),
                    None => format!(
                        "Signing in with {} failed. The hub's log has the reason. {}",
                        provider.name,
                        instead().await?
                    ),
                },
            );
        }
    };

    match linking {
        Some(user) => sso_identities::link(&user, &provider, person).await,
        None => sign_in(&auth, &session, &provider, person).await,
    }
}

async fn arrive(
    provider: &mut SsoProvider,
    flow: &Flow,
    answer: &Answer,
) -> laravel::Result<Result<oidc::Person, oidc::Error>> {
    let discovery = match provider.current_discovery().await? {
        Ok(discovery) => discovery,
        Err(error) => return Ok(Err(error)),
    };

    // With several providers behind one address, one could pass on a code meant for another
    // (RFC 9207). A provider that names itself must be the one this trip went to.
    let named = answer.iss.as_deref();
    if named.is_some_and(|issuer| issuer != discovery.issuer)
        || (named.is_none() && discovery.authorization_response_iss_parameter_supported)
    {
        return Ok(Err(oidc::Error::Token("another provider answered")));
    }
    let Some(code) = &answer.code else {
        return Ok(Err(oidc::Error::Token("the provider sent no code")));
    };

    let Some(client_secret) = provider.client_secret.reveal() else {
        return Ok(Err(oidc::Error::Secret));
    };
    let on_local_network = provider.reaches_local_networks().await?;
    let registration = Registration {
        client_id: &provider.client_id,
        client_secret: &client_secret,
        on_local_network,
    };

    Ok(flow.finish(&discovery, &registration, code).await)
}

/// Opens the startpage and nothing more. No account is ever made or found by email here: every
/// account can unlock everything, so only a link made from inside one counts.
async fn sign_in(
    auth: &Auth<User>,
    session: &Session,
    provider: &SsoProvider,
    person: oidc::Person,
) -> laravel::Result<Response> {
    let identity = SsoIdentity::of_subject(provider, &person.subject).await?;
    // Asked after the link was read: a link can be another issuer's only once the provider changed.
    if provider.unchanged().await?.is_none() {
        return refuse("/login", changed(provider));
    }
    let Some(mut identity) = identity else {
        tracing::warn!(provider = %provider.name, subject = %person.subject, "sign-in by an unlinked identity refused");
        let how = if SsoProvider::is_required().await? {
            "Password logins are off, so someone with a linked account has to allow them before you can link yours."
        } else {
            "Log in with your password, unlock, and link it in Settings › Sign-in."
        };
        return refuse(
            "/login",
            format!("This {} account isn't linked to a hub account. {how}", provider.name),
        );
    };
    let user = User::find_or_fail(identity.user_id).await?;

    unlock::revoke(session);
    // No remember cookie: the provider decides who may come back once the session ends.
    auth.login(&user).await?;
    sso_enforcements::prove(session, &identity, provider);
    update!(identity {
        email: person.email,
        last_used_at: laravel::now().timestamp(),
    })
    .await?;
    tracing::info!(provider = %provider.name, user = user.id, "signed in with a provider");

    Ok(Redirect::intended(home::show, ())
        .without_cookie(unlock::COOKIE)
        .into_response())
}

/// Why an answer is thrown away: the provider that gave it isn't the one the hub has now.
pub fn changed(provider: &SsoProvider) -> String {
    format!("{} was changed in the meantime. Start again.", provider.name)
}

/// What to do when a provider let someone down.
async fn instead() -> laravel::Result<&'static str> {
    Ok(if SsoProvider::is_required().await? {
        "Try again, or allow password logins from the hub's machine."
    } else {
        "Use your password."
    })
}

fn refuse(to: &str, message: impl Into<String>) -> laravel::Result<Response> {
    inertia::flash("error", message.into())?;

    Ok(Redirect::to(to).into_response())
}
