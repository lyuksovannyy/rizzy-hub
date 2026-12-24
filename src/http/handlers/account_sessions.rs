use laravel::auth::Auth;
use laravel::inertia;
use laravel::prelude::*;

use crate::models::User;
use crate::support::account_sessions;

/// Signs one other device out.
pub async fn destroy(
    auth: Auth<User>,
    session: Session,
    Params(id): Params<String>,
    request: Request,
) -> laravel::Result<Redirect> {
    let mut user = auth.user().await?.or_abort(401)?;
    if id == account_sessions::public_id(&session.id()) {
        inertia::flash("error", "That is the session you are using. Log out instead.")?;
        return Ok(Redirect::back());
    }

    let open = account_sessions::open(&user, &session).await?.unwrap_or_default();
    if !open.iter().any(|other| other.id == id) {
        inertia::flash("error", "That session had already ended.")?;
        return Ok(Redirect::back());
    }

    account_sessions::forget_browsers(&auth, &request, &mut user).await?;
    account_sessions::end(&user, |other| other == id).await?;
    inertia::flash("toast", "Signed out there.")?;

    Ok(Redirect::back())
}

/// Signs every other device out.
pub async fn destroy_all(auth: Auth<User>, session: Session, request: Request) -> laravel::Result<Redirect> {
    let mut user = auth.user().await?.or_abort(401)?;
    let before = account_sessions::public_id(&session.id());

    account_sessions::forget_browsers(&auth, &request, &mut user).await?;
    account_sessions::end(&user, |other| other != before).await?;
    inertia::flash("toast", "Signed out everywhere else.")?;

    Ok(Redirect::back())
}
