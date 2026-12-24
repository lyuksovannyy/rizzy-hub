use laravel::auth::Auth;
use laravel::config::Section;
use laravel::http::{Method, Next, middleware};
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::{HomeWidget, User};
use crate::support::unlock;

/// Lets a request through only while full access is unlocked, and pushes the idle deadline
/// forward when it does, unless the page sent the request by itself: an open tab that polls
/// must still lock. A locked request never reaches its handler.
#[middleware]
pub async fn require_unlock(hub: Section<Hub>, session: Session, request: Request, next: Next) -> Response {
    let cookie = request.cookie(unlock::COOKIE);

    if unlock::active_until(&session, cookie.as_deref(), &hub).is_some() {
        if request.header(unlock::POLL_HEADER).is_none() {
            unlock::touch(&session, &hub);
        }
        return next.run(request).await;
    }

    unlock::revoke(&session);

    refuse(&request)
}

/// The first request after an unlock runs out forgets it and drops the browser's history of
/// the unlocked pages, so Back can't bring them back.
#[middleware]
pub async fn forget_expired_unlock(hub: Section<Hub>, request: Request, next: Next) -> Response {
    let cookie = request.cookie(unlock::COOKIE);
    let expired = request
        .session()
        .is_ok_and(|session| unlock::expire(session, cookie.as_deref(), &hub));
    if expired {
        let _ = inertia::clear_history();
    }

    next.run(request).await
}

/// A page load keeps its URL and shows the locked shell with the unlock dialog over it. An
/// Inertia form goes back to its page, which asks to unlock. Anything else is a plain 403.
/// Inertia answers also drop the browser's history of the unlocked pages, where it is encrypted.
fn refuse(request: &Request) -> Response {
    let inertia_visit = request.header("x-inertia").is_some();
    let websocket = request.header("upgrade").is_some();

    if request.method() == Method::GET && !websocket && (inertia_visit || !request.wants_json()) {
        return inertia::render("Locked", ())
            .with_status(403)
            .clear_history()
            .into_response();
    }

    if inertia_visit {
        let _ = inertia::clear_history();
        return Redirect::back()
            .status(303)
            .with(
                unlock::PROMPT,
                "Full access locked before that was saved. Unlock and try again.",
            )
            .into_response();
    }

    laravel::abort(403).into_response()
}

/// Refuses a change to what the startpage keeps back: while the session is locked and every
/// widget of these kinds is hidden, the data can't be seen, so it can't be changed either.
#[middleware]
pub async fn require_visible(
    auth: Auth<User>,
    hub: Section<Hub>,
    session: Session,
    request: Request,
    next: Next,
    kinds: &'static [&'static str],
) -> laravel::Result<Response> {
    let user = auth.user().await?.or_abort(401)?;
    let hidden = !unlock::is_active(&session, &request, &hub) && !HomeWidget::reveals(&user.widgets(), kinds);

    laravel::abort_unless(!hidden, 403)?;

    Ok(next.run(request).await)
}
