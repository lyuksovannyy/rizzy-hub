use laravel::auth::Auth;
use laravel::config::Section;
use laravel::http::{Method, Next, middleware};
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::{HomeWidget, User};
use crate::support::unlock;

/// Lets a request through only while full access is unlocked, and pushes the idle deadline
/// forward when it does. A locked request never reaches its handler.
#[middleware]
pub async fn require_unlock(hub: Section<Hub>, session: Session, request: Request, next: Next) -> Response {
    let cookie = request.cookie(unlock::COOKIE);

    if unlock::active_until(&session, cookie.as_deref(), &hub).is_some() {
        unlock::touch(&session, &hub);
        return next.run(request).await;
    }

    unlock::revoke(&session);

    refuse(&request)
}

/// A page load keeps its URL and shows the locked shell with the unlock dialog over it. An
/// Inertia form goes back to its page, which asks to unlock. Anything else is a plain 403.
fn refuse(request: &Request) -> Response {
    let inertia_visit = request.header("x-inertia").is_some();
    let websocket = request.header("upgrade").is_some();

    if request.method() == Method::GET && !websocket && (inertia_visit || !request.wants_json()) {
        return inertia::render("Locked", ()).with_status(403).into_response();
    }

    if inertia_visit {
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
